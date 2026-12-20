//! An Agent pairing's Standing approvals (ADR 0016), as Vault settings → Agents shows and
//! changes them: each on a Group the pairing reaches, covering its subgroups, with an optional
//! end and the "also shells and interpreters" box. They let the pairing's `run` and
//! `http_request` use those Entries without asking, so it works unattended, on every host
//! serving the Vault, which they reach through the Vault file.
//!
//! The end is an instant, in whole seconds since 1970 UTC: the UI turns the date the user picks
//! into the end of that day where they are, so the approval allows through it. Every host
//! compares the same instant with its clock, whatever its time zone.

use keefast_agent::{
    AgentPairingId, AgentSettings, AgentSettingsExt, PairingKind, StandingApproval,
    StandingApprovalItem, StandingApprovalsExt, reaches_group,
};
use keefast_core::{Timestamp, Vault};
use serde::Serialize;
use specta::Type;

use super::Core;
use crate::dto::{GroupId, VaultId, whole_seconds};
use crate::error::{ApiError, ApiResult};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_standing_approvals,
            set_standing_approval,
            remove_standing_approval,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// A Standing approval of one Agent pairing.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StandingApprovalView {
    /// The Group it is on.
    pub group: GroupId,
    /// That Group's path from the root Group: empty for the root Group, the Whole Vault, and
    /// `None` once the Vault no longer has it.
    pub path: Option<String>,
    /// Whether the pairing still reaches the Group. Moved out of its Pairing scope or into the
    /// Recycle Bin, it allows nothing until the Group is back in reach.
    pub in_scope: bool,
    /// Whether this version of keefast reads it in full. One it can't, as one a later keefast
    /// wrote, allows nothing, and its Group's Entries ask whatever a Group above allows; it
    /// shows no end and no shells box, and can only be removed.
    pub readable: bool,
    /// When it stops allowing, in seconds since 1970 UTC; `None` until it is removed.
    pub ends_at: Option<u32>,
    /// Whether it has stopped allowing, by the Vault's clock now.
    pub ended: bool,
    /// Whether it also covers shells and interpreters.
    pub shells: bool,
}

/// The Agent pairing `id`, still paired.
fn agent_pairing(settings: &AgentSettings, id: &str) -> ApiResult<AgentPairingId> {
    settings
        .pairings()
        .iter()
        .find(|pairing| pairing.id().as_str() == id && pairing.kind() == PairingKind::Agent)
        .map(|pairing| pairing.id().clone())
        .ok_or_else(|| ApiError::invalid("This Agent pairing was revoked."))
}

/// `pairing`'s Standing approvals in the Vault's tree order, and those on Groups it no longer
/// has after them.
fn views(vault: &Vault, pairing: &AgentPairingId, now: Timestamp) -> Vec<StandingApprovalView> {
    let settings = AgentSettings::of(vault);
    let Some(paired) = settings.pairing(pairing) else {
        return Vec::new();
    };
    let order: Vec<keefast_core::GroupId> = {
        fn walk(group: &keefast_core::Group, out: &mut Vec<keefast_core::GroupId>) {
            out.push(group.id());
            for child in group.groups() {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(vault.root(), &mut out);
        out
    };
    let mut items: Vec<&StandingApprovalItem> = settings.standing_approvals(pairing).collect();
    items.sort_by_key(|item| {
        order
            .iter()
            .position(|group| *group == item.group())
            .unwrap_or(usize::MAX)
    });
    items
        .into_iter()
        .map(|item| {
            let group = item.group();
            let approval = item.approval();
            StandingApprovalView {
                group: group.into(),
                path: keefast_agent::group_path(vault, group),
                in_scope: reaches_group(vault, paired, settings.agent_group(), group),
                readable: approval.is_some(),
                ends_at: approval.and_then(|approval| approval.ends_at.map(whole_seconds)),
                ended: approval.is_some_and(|approval| approval.has_ended(now)),
                shells: approval.is_some_and(|approval| approval.shells),
            }
        })
        .collect()
}

#[tauri::command]
#[specta::specta]
pub async fn get_standing_approvals(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
) -> ApiResult<Vec<StandingApprovalView>> {
    core.read(|workspace| {
        let id = vault.resolve_open(workspace)?;
        let settings = workspace
            .agent_settings(id)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = agent_pairing(&settings, &pairing)?;
        let open = workspace
            .readable_vault(id)
            .ok_or_else(ApiError::vault_not_found)?;
        Ok(views(open.vault(), &pairing, workspace.now()))
    })
}

/// Gives the Agent pairing a Standing approval on `group`, or changes the one it has there:
/// until `ends_at` (seconds since 1970 UTC) or until removed, and covering shells and
/// interpreters if `shells`. The Group must be one the pairing reaches.
#[tauri::command]
#[specta::specta]
pub async fn set_standing_approval(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
    group: GroupId,
    ends_at: Option<u32>,
    shells: bool,
) -> ApiResult<()> {
    let group = group.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = agent_pairing(&settings, &pairing)?;
        let approval = StandingApproval {
            group,
            ends_at: ends_at.map(|seconds| Timestamp::from_unix_seconds(seconds.into())),
            shells,
        };
        workspace
            .set_standing_approval(vault, &pairing, approval)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Removes the Agent pairing's Standing approval on `group`: from its next request on, it asks
/// about those Entries again.
#[tauri::command]
#[specta::specta]
pub async fn remove_standing_approval(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
    group: GroupId,
) -> ApiResult<()> {
    let group = group.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = agent_pairing(&settings, &pairing)?;
        workspace
            .remove_standing_approval(vault, &pairing, group)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keefast_agent::{AgentSettingsExt, StandingApproval, StandingApprovalsExt};
    use keefast_core::Timestamp;
    use keefast_workspace::{LocalStorage, UnlockSecrets, VaultLocation, Workspace};

    use super::views;

    #[test]
    fn approvals_are_shown_in_tree_order_with_whether_they_ended_and_still_answer() {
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
        let mut workspace = Workspace::new(Arc::new(LocalStorage));
        let vault = workspace
            .open_vault(
                &VaultLocation::Local(path),
                &UnlockSecrets::password("fixture-password"),
            )
            .unwrap();
        let root = workspace.vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        let ci = workspace.create_group(vault, dev, "CI").unwrap();
        let old = workspace.create_group(vault, root, "Old").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![root], false)
            .unwrap();
        let id = claude.pairing.id();
        let now = workspace.now();
        let approve = |workspace: &mut Workspace, group, ends_at, shells| {
            workspace
                .set_standing_approval(
                    vault,
                    id,
                    StandingApproval {
                        group,
                        ends_at,
                        shells,
                    },
                )
                .unwrap();
        };
        approve(&mut workspace, ci, Some(now), false);
        approve(&mut workspace, root, None, true);
        approve(&mut workspace, dev, None, false);
        approve(&mut workspace, old, None, false);
        workspace.delete_group(vault, old).unwrap();

        let shown = views(workspace.vault(vault).unwrap().vault(), id, now);

        let rows: Vec<_> = shown
            .iter()
            .map(|view| {
                (
                    view.path.clone().unwrap(),
                    view.in_scope,
                    view.ended,
                    view.shells,
                    view.ends_at,
                )
            })
            .collect();
        let end = u32::try_from(now.unix_seconds()).unwrap();
        assert_eq!(
            rows,
            [
                (String::new(), true, false, true, None),
                ("Dev".to_owned(), true, false, false, None),
                ("Dev/CI".to_owned(), true, true, false, Some(end)),
                ("Recycle Bin/Old".to_owned(), false, false, false, None),
            ]
        );
        assert!(Timestamp::from_unix_seconds(end.into()) == now);
    }

    #[test]
    fn an_approval_this_version_cant_read_is_shown_as_such_with_no_end_or_shells_box() {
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
        let mut workspace = Workspace::new(Arc::new(LocalStorage));
        let vault = workspace
            .open_vault(
                &VaultLocation::Local(path),
                &UnlockSecrets::password("fixture-password"),
            )
            .unwrap();
        let root = workspace.vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![root], false)
            .unwrap();
        let id = claude.pairing.id();
        let key = format!("keefast_AGENT_STANDING_{}_{}", id.as_str(), dev.to_hex());
        workspace
            .set_vault_custom_data(
                vault,
                &[(
                    key,
                    r#"{"ends_at":null,"shells":true,"programs":["gh"]}"#.to_owned(),
                )],
            )
            .unwrap();

        let shown = views(workspace.vault(vault).unwrap().vault(), id, workspace.now());

        assert_eq!(shown.len(), 1);
        let view = &shown[0];
        assert_eq!(view.path.as_deref(), Some("Dev"));
        assert!(!view.readable);
        assert!(view.in_scope);
        assert_eq!(
            (view.ends_at, view.ended, view.shells),
            (None, false, false)
        );
    }
}

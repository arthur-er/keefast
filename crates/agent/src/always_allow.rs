//! The migration of a Default agent policy of always allow to Standing approvals (ADR 0016
//! "The Default agent policy never allows").
//!
//! An older keefast could store always allow, which let every pairing use every Entry it reached,
//! except with a shell or an interpreter, without asking. This version reads it as ask, so it
//! never allows anything by itself, and [`migrate`] turns it into what replaces it: a Standing
//! approval, with no end date and the shells box unticked, for each Agent pairing on each Group
//! it reaches, so that the Agents that worked unattended keep doing so. The policy becomes ask.
//! No notice is shown, since keefast is before 1.0.
//!
//! The hosts run it whenever a Vault becomes usable by Agents: when it is opened or unlocked,
//! and after each Merge, since a copy of the Vault saved by an older keefast can bring always
//! allow back. It never undoes what the user did since: it adds an approval only where the
//! pairing has no item at all for that Group, so one the user removed, ended or changed stays as
//! they left it, and it never ticks a shells box. Gateway pairings are left alone: always allow
//! never decided their resolves.

use std::collections::BTreeSet;

use keefast_workspace::{EditVaultError, VaultId, Workspace};

use crate::settings::POLICY_KEY;
use crate::standing::{self, StandingApproval, reaches_group};
use crate::{AgentSettingsError, AgentSettingsExt, DefaultAgentPolicy, PairingKind};

/// Migrates the Vault `vault`'s Default agent policy of always allow, if it has one, in one edit;
/// whether it changed anything.
pub(crate) fn migrate(
    workspace: &mut Workspace,
    vault: VaultId,
) -> Result<bool, AgentSettingsError> {
    let settings = workspace
        .agent_settings(vault)
        .ok_or(EditVaultError::VaultNotOpen)?;
    if !settings.holds_always_allow() {
        return Ok(false);
    }
    let open = workspace
        .readable_vault(vault)
        .ok_or(EditVaultError::VaultNotOpen)?
        .vault();
    // Every Standing approval item, removed ones included: an empty item is one the user
    // removed, or that narrowing the scope or revoking left empty, and stays so.
    let items: BTreeSet<String> = open.custom_data().map(|(key, _)| key).collect();
    let mut changes = Vec::new();
    for pairing in settings.pairings() {
        if pairing.kind() != PairingKind::Agent {
            continue;
        }
        let mut groups = vec![pairing.group()];
        groups.extend(pairing.scope().iter().copied());
        let mut given = BTreeSet::new();
        for group in groups {
            // Only a Group the pairing reaches now, never one in the Recycle Bin or gone.
            if !reaches_group(open, pairing, settings.agent_group(), group)
                || !given.insert(group.to_hex())
            {
                continue;
            }
            let key = standing::key(pairing.id(), group);
            if items.contains(&key) {
                continue;
            }
            let approval = StandingApproval {
                group,
                ends_at: None,
                shells: false,
            };
            changes.push((key, standing::written(&approval)));
        }
    }
    changes.push((
        POLICY_KEY.to_owned(),
        DefaultAgentPolicy::Ask.value().to_owned(),
    ));
    workspace.set_vault_custom_data(vault, &changes)?;
    Ok(true)
}

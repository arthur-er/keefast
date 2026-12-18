//! The migration of a Default agent policy of always allow to Standing approvals (ADR 0016
//! "The Default agent policy never allows").
//!
//! An older keefast could store always allow, which let every pairing use every Entry it reached,
//! except with a shell or an interpreter, without asking. This version reads it as ask, so it
//! never allows anything by itself, and [`migrate`] turns it into what replaces it: a Standing
//! approval, with no end date and the shells box unticked, for each Agent pairing on the
//! outermost Groups it reaches, so that the Agents that worked unattended keep doing so. The
//! policy becomes ask. No notice is shown, since keefast is before 1.0.
//!
//! The hosts run it whenever a Vault becomes usable by Agents: when it is opened or unlocked,
//! and after each Merge, since a copy of the Vault saved by an older keefast can bring always
//! allow back. It never undoes what the user did since:
//!
//! - It adds an approval only where the pairing has no item at all for that Group, so one the
//!   user removed, ended or changed stays as they left it, and it never ticks a shells box.
//! - What it writes is dated from when always allow was stored, not from when it runs: the
//!   approvals at that moment and the policy one second later. Every copy that migrates the same
//!   always allow writes the same items at the same time, so a copy read before the user changed
//!   the migrated Vault, and migrated later elsewhere, loses the Merge to the user's changes.
//!
//! It puts no approval on a Group Hidden from Agents, which no pairing reaches, nor on a Group
//! inside another it gives one to, as a pairing's own subgroup inside a Whole Vault scope: only
//! the nearest approval counts, so one there would keep the subgroup unattended on these terms
//! whatever the user later sets above it. Gateway pairings are left alone: always allow never
//! decided their resolves.

use std::collections::BTreeSet;

use keefast_core::{GroupId, Timestamp, Vault};
use keefast_workspace::{EditVaultError, VaultId, Workspace};

use crate::scope::hidden_group;
use crate::settings::POLICY_KEY;
use crate::standing::{self, StandingApproval, groups_down_to, reaches_group};
use crate::{AgentSettingsError, AgentSettingsExt, DefaultAgentPolicy, PairingKind};

/// Migrates the Vault `vault`'s Default agent policy of always allow, if it has one; whether it
/// changed anything.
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
    // When always allow was stored; one with no time, as one written by hand, dates from 1970,
    // so that anything the user changed since wins.
    let allowed_at = open
        .custom_data_modified(POLICY_KEY)
        .unwrap_or(Timestamp::from_unix_seconds(0));
    // Every Standing approval item, removed ones included: an empty item is one the user
    // removed, or that narrowing the scope or revoking left empty, and stays so.
    let items: BTreeSet<String> = open.custom_data().map(|(key, _)| key).collect();
    let mut approvals = Vec::new();
    for pairing in settings.pairings() {
        if pairing.kind() != PairingKind::Agent {
            continue;
        }
        // Only Groups the pairing reaches now: never one in the Recycle Bin, gone, or Hidden
        // from Agents, which no pairing reaches and on which the app gives no approval.
        let mut reached: Vec<GroupId> = Vec::new();
        for group in std::iter::once(pairing.group()).chain(pairing.scope().iter().copied()) {
            if !reached.contains(&group)
                && reaches_group(open, pairing, settings.agent_group(), group)
                && !hidden_group(open, &settings, group)
            {
                reached.push(group);
            }
        }
        for group in outermost(open, &reached) {
            let key = standing::key(pairing.id(), group);
            if !items.contains(&key) {
                let approval = StandingApproval {
                    group,
                    ends_at: None,
                    shells: false,
                };
                approvals.push((key, standing::written(&approval)));
            }
        }
    }
    let policy = [(
        POLICY_KEY.to_owned(),
        DefaultAgentPolicy::Ask.value().to_owned(),
    )];
    workspace.set_vault_custom_data_at(vault, &approvals, allowed_at)?;
    workspace.set_vault_custom_data_at(
        vault,
        &policy,
        Timestamp::from_unix_seconds(allowed_at.unix_seconds() + 1),
    )?;
    Ok(true)
}

/// Of `groups`, those inside none of the others.
fn outermost(vault: &Vault, groups: &[GroupId]) -> Vec<GroupId> {
    groups
        .iter()
        .copied()
        .filter(|group| {
            let above = groups_down_to(vault, *group).unwrap_or_default();
            !groups
                .iter()
                .any(|other| other != group && above.contains(other))
        })
        .collect()
}

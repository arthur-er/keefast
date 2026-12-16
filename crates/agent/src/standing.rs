//! Standing approvals (ADR 0016 "A Standing approval", "One order decides"): a pairing's
//! approval, given by the user ahead of time, to use the Entries of one Group of its Pairing
//! scope, and of its subgroups, without asking, until the user removes it or until an end date.
//! It covers `run` and `http_request`, shells and interpreters only when its shells box is
//! ticked, and never `reveal_secret`.
//!
//! Each lives in the Vault's custom data as a timed item of its own, per pairing and Group, so
//! that a Merge keeps the newest of each: approvals given to two Groups on two copies of the
//! Vault both survive, and one removed on one copy while another is edited on the other keeps
//! both changes. A removed approval is left empty, since a Merge never removes an item.
//!
//! The rule [`decide`] adds to [`crate::decision`]'s chain asks only the nearest Group, at or
//! above the Entry and within what the pairing reaches, that carries an approval for the
//! pairing. If that approval has ended, or doesn't cover the shell or interpreter used, nothing
//! further up answers either: an approval on a subgroup narrows one on its parent.

use keefast_core::{EntryId, Group, GroupId, Timestamp, Vault};
use keefast_workspace::{EditVaultError, VaultId, Workspace};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::audit::DecidingRule;
use crate::decision::{Decision, Use, Verdict};
use crate::scope::PairingScope;
use crate::{AgentPairing, AgentPairingId, AgentSettingsError, AgentSettingsExt, PairingKind};

/// Each Standing approval, under this prefix plus `<pairing id>_<Group UUID>`, as JSON (see
/// [`StoredApproval`]); empty once removed.
pub(crate) const STANDING_PREFIX: &str = "keefast_AGENT_STANDING_";

/// A Standing approval on one Group, for one pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingApproval {
    /// The Group it is on; it covers its subgroups too.
    pub group: GroupId,
    /// The moment it stops allowing, by the Workspace's clock: it allows while the time is
    /// before it. `None` until the user removes it.
    pub ends_at: Option<Timestamp>,
    /// Whether it also covers shells and interpreters ("also shells and interpreters").
    pub shells: bool,
}

impl StandingApproval {
    /// Whether it has ended at `now`.
    pub fn has_ended(&self, now: Timestamp) -> bool {
        self.ends_at.is_some_and(|end| now >= end)
    }
}

/// A Standing approval as JSON in the Vault. Keys a later keefast adds are kept when this one
/// rewrites it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredApproval {
    /// The end, in seconds since 1970-01-01 UTC: an instant, the same on every host whatever its
    /// time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ends_at: Option<i64>,
    #[serde(default)]
    shells: bool,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

fn key(pairing: &AgentPairingId, group: GroupId) -> String {
    format!("{STANDING_PREFIX}{}_{}", pairing.as_str(), group.to_hex())
}

/// The Standing approval stored under `key` with `value`, and its pairing, unless it was
/// removed or can't be read, as one edited by hand.
pub(crate) fn read(key: &str, value: &str) -> Option<(AgentPairingId, StandingApproval)> {
    let (pairing, group) = key.strip_prefix(STANDING_PREFIX)?.rsplit_once('_')?;
    let group = GroupId::from_hex(group)?;
    let stored: StoredApproval = serde_json::from_str(value).ok()?;
    Some((
        AgentPairingId::from_stored(pairing),
        StandingApproval {
            group,
            ends_at: stored.ends_at.map(Timestamp::from_unix_seconds),
            shells: stored.shells,
        },
    ))
}

/// The Group ids from the root Group down to `group`, both included, if the Vault has it.
fn groups_down_to(vault: &Vault, group: GroupId) -> Option<Vec<GroupId>> {
    fn find(at: &Group, group: GroupId, path: &mut Vec<GroupId>) -> bool {
        path.push(at.id());
        if at.id() == group || at.groups().iter().any(|child| find(child, group, path)) {
            return true;
        }
        path.pop();
        false
    }
    let mut path = Vec::new();
    find(vault.root(), group, &mut path).then_some(path)
}

/// The Group ids from the root Group down to the Group holding `entry`.
fn groups_above_entry(vault: &Vault, entry: EntryId) -> Option<Vec<GroupId>> {
    fn find(at: &Group, entry: EntryId, path: &mut Vec<GroupId>) -> bool {
        path.push(at.id());
        if at.entries().iter().any(|held| held.id() == entry)
            || at.groups().iter().any(|child| find(child, entry, path))
        {
            return true;
        }
        path.pop();
        false
    }
    let mut path = Vec::new();
    find(vault.root(), entry, &mut path).then_some(path)
}

/// Of `groups`, the root Group's line down to one Group, those `pairing` reaches: from the first
/// that is a Group of its Pairing scope, or its own subgroup while that is in the Agent group,
/// down. Empty when it reaches none of them, or when one of them is the Recycle Bin.
fn reached<'g>(
    vault: &Vault,
    pairing: &AgentPairing,
    agent_group: Option<GroupId>,
    groups: &'g [GroupId],
) -> &'g [GroupId] {
    if groups
        .iter()
        .any(|group| vault.recycle_bin() == Some(*group))
    {
        return &[];
    }
    let first = groups.iter().enumerate().position(|(at, group)| {
        pairing.scope().contains(group)
            || (*group == pairing.group()
                && agent_group.is_some_and(|agents| groups[..at].contains(&agents)))
    });
    first.map_or(&[], |first| &groups[first..])
}

/// Whether `pairing` reaches `group`: whether it is in its Pairing scope, inside a Group of it,
/// or its own subgroup or inside it, never in the Recycle Bin. A Standing approval goes only on
/// such a Group, and answers only while its Group is one.
pub fn reaches_group(
    vault: &Vault,
    pairing: &AgentPairing,
    agent_group: Option<GroupId>,
    group: GroupId,
) -> bool {
    groups_down_to(vault, group)
        .is_some_and(|groups| !reached(vault, pairing, agent_group, &groups).is_empty())
}

/// The rule of [`crate::decision`] for Standing approvals: `Allow`, by
/// [`DecidingRule::StandingApproval`], when the nearest Group at or above `entry`, within what
/// the pairing reaches, that carries an approval for it carries one in force at `now` that
/// covers `used`; otherwise it doesn't answer. A gateway's resolve is left to its own rule.
pub(crate) fn decide(
    scope: &PairingScope<'_>,
    entry: EntryId,
    used: &Use<'_>,
    now: Timestamp,
) -> Option<Decision> {
    if !matches!(used, Use::Agent(_)) {
        return None;
    }
    let pairing = scope.pairing();
    let settings = scope.settings();
    let groups = groups_above_entry(scope.vault(), entry)?;
    let reached = reached(scope.vault(), pairing, settings.agent_group(), &groups);
    let nearest = reached
        .iter()
        .rev()
        .find_map(|group| settings.standing_approval(pairing.id(), *group))?;
    let covers = !nearest.has_ended(now) && (nearest.shells || !used.is_shell_or_interpreter());
    covers.then_some(Decision {
        verdict: Verdict::Allow,
        by: DecidingRule::StandingApproval,
    })
}

/// Giving and removing a pairing's Standing approvals through the Workspace that holds its
/// Vault unlocked. Each change leaves the Vault with unsaved changes, unless it changes nothing.
pub trait StandingApprovalsExt {
    /// Gives the Agent pairing `pairing` the Standing approval `approval`, or changes the one it
    /// has on that Group. The Group must be one the pairing reaches.
    fn set_standing_approval(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        approval: StandingApproval,
    ) -> Result<(), AgentSettingsError>;

    /// Removes the pairing's Standing approval on `group`, if it has one: from the next request
    /// on, it allows nothing.
    fn remove_standing_approval(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        group: GroupId,
    ) -> Result<(), AgentSettingsError>;
}

impl StandingApprovalsExt for Workspace {
    fn set_standing_approval(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        approval: StandingApproval,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        let pairing = settings
            .pairing_of_kind(pairing, PairingKind::Agent)
            .ok_or(AgentSettingsError::PairingNotFound)?;
        let open = self
            .readable_vault(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        if !reaches_group(
            open.vault(),
            pairing,
            settings.agent_group(),
            approval.group,
        ) {
            return Err(AgentSettingsError::NotInPairingScope);
        }
        if settings.standing_approval(pairing.id(), approval.group) == Some(&approval) {
            return Ok(());
        }
        let stored = StoredApproval {
            ends_at: approval.ends_at.map(Timestamp::unix_seconds),
            shells: approval.shells,
            unknown: Map::new(),
        };
        let json = serde_json::to_string(&stored).expect("a Standing approval is plain JSON");
        let key = key(pairing.id(), approval.group);
        Ok(self.set_vault_custom_data(vault, &[(key, json)])?)
    }

    fn remove_standing_approval(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        group: GroupId,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        let pairing = settings
            .pairing(pairing)
            .ok_or(AgentSettingsError::PairingNotFound)?;
        // Never given: nothing to leave empty.
        if settings.standing_approval(pairing.id(), group).is_none() {
            return Ok(());
        }
        let key = key(pairing.id(), group);
        Ok(self.set_vault_custom_data(vault, &[(key, String::new())])?)
    }
}

/// The items that leave every Standing approval of `pairing` empty, as revoking it does.
pub(crate) fn removed_items(
    approvals: &[(AgentPairingId, StandingApproval)],
    pairing: &AgentPairingId,
) -> Vec<(String, String)> {
    approvals
        .iter()
        .filter(|(of, _)| of == pairing)
        .map(|(_, approval)| (key(pairing, approval.group), String::new()))
        .collect()
}

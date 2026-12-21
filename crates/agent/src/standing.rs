//! Standing approvals (ADR 0016 "A Standing approval", "One order decides"): a pairing's
//! approval, given by the user ahead of time, to use the Entries of one Group of its Pairing
//! scope, and of its subgroups, without asking, until the user removes it or until an end date.
//! It covers `run` and `http_request`, shells and interpreters only when its shells box is
//! ticked, and never `reveal_secret`. It also covers a write by a pairing that may write in its
//! scope ([`decide_write`]): the Entry changed, or the Group a new one goes in, under the nearest
//! approval in force, whatever its shells box, since a write runs no program.
//!
//! Each lives in the Vault's custom data as a timed item of its own, per pairing and Group, so
//! that a Merge keeps the newest of each: approvals given to two Groups on two copies of the
//! Vault both survive, and one removed on one copy while another is edited on the other keeps
//! both changes. A removed approval is left empty, since a Merge never removes an item.
//!
//! An item this version can't read in full, as one edited by hand or one a later keefast wrote
//! with more to it, is kept as [`StandingApprovalItem::Unreadable`]: it allows nothing, and as
//! the nearest it stops the search upward, so it is never read as wider than it was written.
//! A change made through this version rewrites the item whole.
//!
//! The rule [`decide`] adds to [`crate::decision`]'s chain asks only the nearest Group, at or
//! above the Entry and within what the pairing reaches, that carries an approval for the
//! pairing. If that approval has ended, doesn't cover the shell or interpreter used, or can't
//! be read, nothing further up answers either: an approval on a subgroup narrows one on its
//! parent.
//!
//! A Gateway pairing's Standing approvals aren't stored: every Group it is given, and its own
//! subgroup, carries one for as long as it is in the pairing's scope (ADR 0016 "Gateways are
//! pairings like any other"). It has no end date and no shells box, since a resolve names no
//! program, and it is taken away with its Group, by narrowing the scope or revoking the
//! pairing, which leaves nothing behind to Merge. So every Gateway pairing, one made before
//! Standing approvals included, resolves what it reaches without a prompt, on every copy of
//! the Vault, and the only rule that asks about its resolve is Always ask
//! ([`crate::decision::decide_resolve`]). Items stored for a Gateway pairing, which this version
//! never writes, are never read: [`decide`] answers only an Agent pairing's uses.

use keefast_core::{EntryId, Group, GroupId, Timestamp, Vault};
use keefast_workspace::{EditVaultError, VaultId, Workspace};
use serde_json::Value;

use crate::audit::DecidingRule;
use crate::decision::{Decision, Use, Verdict, Written};
use crate::scope::{PairingScope, hidden_group};
use crate::{
    AgentPairing, AgentPairingId, AgentSettings, AgentSettingsError, AgentSettingsExt, PairingKind,
};

/// Each Standing approval, under this prefix plus `<pairing id>_<Group UUID in lowercase hex>`,
/// as JSON (see [`terms`]); empty once removed.
pub(crate) const STANDING_PREFIX: &str = "keefast_AGENT_STANDING_";

/// The latest end a Standing approval can be given, in seconds since 1970-01-01 UTC:
/// 9999-12-31 23:59:59 UTC, the last second of a date a Vault keeps.
pub const LATEST_END: i64 = 253_402_300_799;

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

/// What a pairing's item for one Group holds, as this version of keefast reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StandingApprovalItem {
    /// A Standing approval this version reads in full.
    Approval(StandingApproval),
    /// One on this Group that this version can't read in full: it allows nothing, and the user
    /// can remove it.
    Unreadable(GroupId),
}

impl StandingApprovalItem {
    /// The Group it is on.
    pub fn group(&self) -> GroupId {
        match self {
            Self::Approval(approval) => approval.group,
            Self::Unreadable(group) => *group,
        }
    }

    /// The Standing approval, if this version reads it.
    pub fn approval(&self) -> Option<&StandingApproval> {
        match self {
            Self::Approval(approval) => Some(approval),
            Self::Unreadable(_) => None,
        }
    }
}

pub(crate) fn key(pairing: &AgentPairingId, group: GroupId) -> String {
    format!("{STANDING_PREFIX}{}_{}", pairing.as_str(), group.to_hex())
}

/// The item stored under `key` with `value`, and its pairing, unless it was removed. Only the
/// key this version writes counts: another spelling of the Group's UUID would be a second item
/// for the same Group, which removing the approval wouldn't empty.
pub(crate) fn read(key: &str, value: &str) -> Option<(AgentPairingId, StandingApprovalItem)> {
    let (pairing, group) = key.strip_prefix(STANDING_PREFIX)?.rsplit_once('_')?;
    let pairing = AgentPairingId::from_stored(pairing);
    let group = GroupId::from_hex(group)?;
    if value.is_empty() || key != self::key(&pairing, group) {
        return None;
    }
    let item = match terms(value) {
        Some((ends_at, shells)) => StandingApprovalItem::Approval(StandingApproval {
            group,
            ends_at,
            shells,
        }),
        None => StandingApprovalItem::Unreadable(group),
    };
    Some((pairing, item))
}

/// The end and the shells box of a stored Standing approval, if this version reads it in full.
/// It is written as exactly `{"ends_at":<end>,"shells":<true or false>}`, where the end is
/// whole seconds since 1970-01-01 UTC, an instant the same on every host whatever its time
/// zone, from 0 to [`LATEST_END`], or `null` for no end date. Anything else, a missing or
/// unknown key included, can't be read.
fn terms(value: &str) -> Option<(Option<Timestamp>, bool)> {
    let Value::Object(object) = serde_json::from_str::<Value>(value).ok()? else {
        return None;
    };
    if object.len() != 2 {
        return None;
    }
    let ends_at = match object.get("ends_at")? {
        Value::Null => None,
        end => Some(end.as_i64().filter(|end| (0..=LATEST_END).contains(end))?),
    };
    let shells = object.get("shells")?.as_bool()?;
    Some((ends_at.map(Timestamp::from_unix_seconds), shells))
}

/// `approval` as [`terms`] reads it.
pub(crate) fn written(approval: &StandingApproval) -> String {
    serde_json::json!({
        "ends_at": approval.ends_at.map(Timestamp::unix_seconds),
        "shells": approval.shells,
    })
    .to_string()
}

/// The Group ids from the root Group down to `group`, both included, if the Vault has it.
pub(crate) fn groups_down_to(vault: &Vault, group: GroupId) -> Option<Vec<GroupId>> {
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
/// down. Empty when it reaches none of them, or when one of them is the Recycle Bin or the Group
/// a pairing that needs a new subgroup was made with.
fn reached<'g>(
    vault: &Vault,
    pairing: &AgentPairing,
    agent_group: Option<GroupId>,
    groups: &'g [GroupId],
) -> &'g [GroupId] {
    // The Group a pairing that needs a new subgroup was made with is out of its reach, as
    // [`PairingScope`] leaves it out (#270).
    if groups
        .iter()
        .any(|group| vault.recycle_bin() == Some(*group) || pairing.left_subgroup() == Some(*group))
    {
        return &[];
    }
    let first = groups.iter().enumerate().position(|(at, group)| {
        pairing.scope().contains(group)
            || (pairing.own_subgroup() == Some(*group)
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

/// Of `groups`, the Groups a Standing approval for `pairing` goes on when it is given unattended
/// work on all of them at once, as Connect's Unattended and the migration of always allow give
/// it: those it reaches, none Hidden from Agents, which no pairing reaches, and none inside
/// another of them, since only the nearest approval counts and one there would keep that Group
/// on these terms whatever the user later sets above it. In the order of `groups`, once each.
pub fn unattended_groups(
    vault: &Vault,
    settings: &AgentSettings,
    pairing: &AgentPairing,
    groups: &[GroupId],
) -> Vec<GroupId> {
    let mut reached: Vec<GroupId> = Vec::new();
    for group in groups.iter().copied() {
        if !reached.contains(&group)
            && reaches_group(vault, pairing, settings.agent_group(), group)
            && !hidden_group(vault, settings, group)
        {
            reached.push(group);
        }
    }
    reached
        .iter()
        .copied()
        .filter(|group| {
            let above = groups_down_to(vault, *group).unwrap_or_default();
            !reached
                .iter()
                .any(|other| other != group && above.contains(other))
        })
        .collect()
}

/// The Groups Unattended gives `pairing` a Standing approval on: its whole Pairing scope, its
/// own subgroup and the Groups it was given, as [`unattended_groups`] keeps them. Connect's
/// Unattended and the migration of always allow both give exactly these (a coordinator decision
/// of 2026-12-18), so a pairing given Groups still uses the Entries it stores in its own subgroup
/// without asking.
pub fn unattended_scope(
    vault: &Vault,
    settings: &AgentSettings,
    pairing: &AgentPairing,
) -> Vec<GroupId> {
    let mut groups: Vec<GroupId> = pairing.own_subgroup().into_iter().collect();
    groups.extend(pairing.scope().iter().copied());
    unattended_groups(vault, settings, pairing, &groups)
}

/// The rule of [`crate::decision`] for Standing approvals: `Allow`, by
/// [`DecidingRule::StandingApproval`], when the nearest Group at or above `entry`, within what
/// the pairing reaches, that carries an approval for it carries one in force at `now` that
/// covers `used`; otherwise it doesn't answer.
pub(crate) fn decide(
    scope: &PairingScope<'_>,
    entry: EntryId,
    used: &Use<'_>,
    now: Timestamp,
) -> Option<Decision> {
    let pairing = scope.pairing();
    let settings = scope.settings();
    let groups = groups_above_entry(scope.vault(), entry)?;
    let reached = reached(scope.vault(), pairing, settings.agent_group(), &groups);
    let nearest = reached
        .iter()
        .rev()
        .find_map(|group| settings.standing_approval(pairing.id(), *group))?
        .approval()?;
    let covers = !nearest.has_ended(now) && (nearest.shells || !used.is_shell_or_interpreter());
    covers.then_some(Decision {
        verdict: Verdict::Allow,
        by: DecidingRule::StandingApproval,
    })
}

/// The rule of [`crate::decision::decide_write`] for Standing approvals: `Allow`, by
/// [`DecidingRule::StandingApproval`], when the nearest Group at or above what is written, within
/// what the pairing reaches, that carries an approval for it carries one in force at `now`. A
/// write runs no program, so the shells box doesn't matter. A Gateway pairing's Groups each
/// carry its Standing approval, with no end, so for one, reaching the Group is being covered.
pub(crate) fn decide_write(
    scope: &PairingScope<'_>,
    written: Written,
    now: Timestamp,
) -> Option<Decision> {
    let pairing = scope.pairing();
    let settings = scope.settings();
    let groups = match written {
        Written::Entry(entry) => groups_above_entry(scope.vault(), entry)?,
        Written::NewIn(group) => groups_down_to(scope.vault(), group)?,
    };
    let reached = reached(scope.vault(), pairing, settings.agent_group(), &groups);
    let covered = match pairing.kind() {
        PairingKind::Gateway => !reached.is_empty(),
        PairingKind::Agent => reached
            .iter()
            .rev()
            .find_map(|group| settings.standing_approval(pairing.id(), *group))
            .and_then(StandingApprovalItem::approval)
            .is_some_and(|nearest| !nearest.has_ended(now)),
    };
    covered.then_some(Decision {
        verdict: Verdict::Allow,
        by: DecidingRule::StandingApproval,
    })
}

/// Giving and removing a pairing's Standing approvals through the Workspace that holds its
/// Vault unlocked. Each change leaves the Vault with unsaved changes, unless it changes nothing.
pub trait StandingApprovalsExt {
    /// Gives the Agent pairing `pairing` the Standing approval `approval`, or changes the one it
    /// has on that Group, rewriting it whole. The Group must be one the pairing reaches, and
    /// the end no later than [`LATEST_END`].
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
        if approval
            .ends_at
            .is_some_and(|end| !(0..=LATEST_END).contains(&end.unix_seconds()))
        {
            return Err(AgentSettingsError::EndOutOfRange);
        }
        let key = key(pairing.id(), approval.group);
        let value = written(&approval);
        let item = StandingApprovalItem::Approval(approval);
        if settings.standing_approval(pairing.id(), item.group()) == Some(&item) {
            return Ok(());
        }
        Ok(self.set_vault_custom_data(vault, &[(key, value)])?)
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

/// The item that leaves `pairing`'s Standing approval on `group` empty.
pub(crate) fn removed_item(pairing: &AgentPairingId, group: GroupId) -> (String, String) {
    (key(pairing, group), String::new())
}

/// The items that leave every Standing approval of `pairing` empty, as revoking it does.
pub(crate) fn removed_items(
    items: &[(AgentPairingId, StandingApprovalItem)],
    pairing: &AgentPairingId,
) -> Vec<(String, String)> {
    items
        .iter()
        .filter(|(of, _)| of == pairing)
        .map(|(_, item)| removed_item(pairing, item.group()))
        .collect()
}

//! `PairingScope`: what one pairing, Agent or Gateway, can reach in a Vault (ADR 0012 "What
//! Agents see, and who they are" and "Agents create secrets", ADR 0015 "Writes stay in its own
//! subgroup", ADR 0016).
//!
//! A pairing reads the Entries in its own subgroup of the Agent group and in the Groups it was
//! given, anywhere in the Vault and up to the whole Vault (the root Group), with their
//! subgroups, never the Recycle Bin's and never one Hidden from Agents: an Entry so marked, or
//! any Entry in a Group so marked, at any depth, is left out of the walk as the Recycle Bin is,
//! so every pairing is told of it exactly what it is told of an Entry that doesn't exist, and
//! never writes it. The Agent group only holds the own subgroups: it bounds nothing. A pairing
//! with the create right writes Entries directly in its own subgroup, while that subgroup is
//! still in the Agent group; with "may write in its scope" too, it also writes anywhere else in
//! its scope: in each Group it reaches ([`PairingScope::group`]) and each Entry it reads, and
//! nowhere else, so no path, UUID or name it gives can take a write out of its scope. Its own
//! subgroup is known by its Group, never by its name or its path: two Groups may share a path,
//! and an Entry in the one the pairing only reads then has a path that looks like one of its own.
//! A pairing that [needs a new subgroup](crate::AgentPairing::needs_new_subgroup) has none, and
//! the Group it was made with is left out of its walk whatever its scope says, so it neither
//! reads nor writes there through any tool, a gateway's included, and no Standing approval of
//! its answers there.
//!
//! A Secret reference's path starts at the root Group, which it leaves out: the names of the
//! Groups below it, then the Entry's title, joined by `/`.
//!
//! [`AgentSession`](crate::AgentSession) and [`GatewaySession`](crate::gateway::GatewaySession)
//! both look at a Vault through a scope, read afresh for each request, so what a pairing reaches
//! is decided here once; what each shows of an Entry, how it audits and how it answers stay
//! theirs.

use keefast_core::{Entry, EntryId, Group, GroupId, Vault};
use keefast_workspace::{VaultId, Workspace};
use secrecy::ExposeSecret;
use zeroize::Zeroizing;

use crate::{AgentPairing, AgentPairingId, AgentSettings, PairingKind};

/// Why a scope can't be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ScopeError {
    #[error("the Vault is locked")]
    Locked,
    /// The pairing is gone, revoked, or of the other kind.
    #[error("the Vault has no such pairing of that kind")]
    NotPaired,
}

/// Why [`PairingScope::find`] found no single Entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// No Entry the pairing reads has that UUID or path.
    Unknown,
    /// More than one Entry the pairing reads has that path. Entries outside its scope never
    /// make a path ambiguous.
    Ambiguous,
}

/// Why a Secret reference names no value, each with the reference.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReferenceError {
    #[error("{0} names no field")]
    NoField(String),
    #[error("no Entry the pairing reads matches {0}")]
    Unknown(String),
    #[error("{0} matches more than one Entry")]
    Ambiguous(String),
    #[error("the Entry {0} names has no such field, or it is empty")]
    UnknownField(String),
}

/// An Entry a pairing reads.
#[derive(Debug, Clone)]
pub struct Readable<'v> {
    pub entry: &'v Entry,
    /// Its Groups below the root Group and its title, joined by `/`, as a Secret reference's
    /// path names it.
    pub path: String,
    /// Whether it is directly in the pairing's own subgroup, so the pairing may write it.
    pub own: bool,
    /// Whether it is anywhere under the Agent group but in the pairing's own subgroup, where
    /// "may write in its scope" never writes: in another pairing's own subgroup, even one
    /// nested in this pairing's, one a revoked pairing left, or any other Group there.
    pub others: bool,
}

/// A Group a pairing reaches: one of its Pairing scope, below one, or its own subgroup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachedGroup {
    pub id: GroupId,
    /// The names of the Groups below the root Group down to it, joined by `/`: empty for the
    /// root Group itself, which is shown as [`WHOLE_VAULT`].
    pub path: String,
    /// Whether it is the pairing's own subgroup, in the Agent group.
    pub own: bool,
    /// Whether it is the Agent group itself, or any Group under it but the pairing's own
    /// subgroup and the Groups in that up to another pairing's own subgroup nested there, where
    /// "may write in its scope" never writes.
    pub others: bool,
}

/// What one pairing can reach in a Vault, as the Vault is now.
pub struct PairingScope<'v> {
    vault: &'v Vault,
    settings: AgentSettings,
    pairing: AgentPairing,
    readable: Vec<Readable<'v>>,
    groups: Vec<ReachedGroup>,
    own_path: Option<String>,
}

impl<'v> PairingScope<'v> {
    /// The scope of the pairing `pairing` of `kind` in the Vault `id`: `Locked` while that Vault
    /// is, and `NotPaired` once the pairing is gone, or if it is of the other kind.
    pub fn open(
        workspace: &'v Workspace,
        id: VaultId,
        pairing: &AgentPairingId,
        kind: PairingKind,
    ) -> Result<Self, ScopeError> {
        let vault = workspace.readable_vault(id).ok_or(ScopeError::Locked)?;
        Self::of(vault.vault(), pairing, kind).ok_or(ScopeError::NotPaired)
    }

    /// The scope of the pairing `pairing` of `kind` in `vault`; `None` if it has none of that
    /// kind.
    pub fn of(vault: &'v Vault, pairing: &AgentPairingId, kind: PairingKind) -> Option<Self> {
        let settings = AgentSettings::of(vault);
        let pairing = settings.pairing_of_kind(pairing, kind)?.clone();
        let mut walk = Walk {
            vault,
            settings: &settings,
            pairing: &pairing,
            agent_group: settings.agent_group(),
            readable: Vec::new(),
            groups: Vec::new(),
            own_path: None,
        };
        walk.group(vault.root(), None, false, false, None);
        let Walk {
            readable,
            groups,
            own_path,
            ..
        } = walk;
        Some(Self {
            vault,
            settings,
            pairing,
            readable,
            groups,
            own_path,
        })
    }

    pub fn pairing(&self) -> &AgentPairing {
        &self.pairing
    }

    /// The Vault's Agent settings, read with the scope.
    pub fn settings(&self) -> &AgentSettings {
        &self.settings
    }

    pub fn vault(&self) -> &'v Vault {
        self.vault
    }

    /// The Entries the pairing reads, in the Vault's order.
    pub fn entries(&self) -> &[Readable<'v>] {
        &self.readable
    }

    /// The Entry with the UUID `id`, if the pairing reads it.
    pub fn entry(&self, id: EntryId) -> Option<&Readable<'v>> {
        self.readable
            .iter()
            .find(|readable| readable.entry.id() == id)
    }

    /// The one Entry `name` names among those the pairing reads: by its UUID in hex, or else by
    /// its path.
    pub fn find(&self, name: &str) -> Result<&Readable<'v>, Lookup> {
        let by_uuid = EntryId::from_hex(name);
        let mut matches = self.readable.iter().filter(|readable| match by_uuid {
            Some(id) => readable.entry.id() == id,
            None => readable.path == name,
        });
        let found = matches.next().ok_or(Lookup::Unknown)?;
        if matches.next().is_some() {
            return Err(Lookup::Ambiguous);
        }
        Ok(found)
    }

    /// The Entry and value the Secret reference `reference` names: an Entry's UUID or path, then
    /// `#` and a field. The last `#` splits them, since titles may have one in them and field
    /// names rarely do. An empty field names no value.
    pub fn resolve(
        &self,
        reference: &str,
    ) -> Result<(&'v Entry, Zeroizing<String>), ReferenceError> {
        let (name, field) = reference
            .rsplit_once('#')
            .ok_or_else(|| ReferenceError::NoField(reference.to_owned()))?;
        let entry = match self.find(name) {
            Ok(found) => found.entry,
            Err(Lookup::Unknown) => return Err(ReferenceError::Unknown(reference.to_owned())),
            Err(Lookup::Ambiguous) => return Err(ReferenceError::Ambiguous(reference.to_owned())),
        };
        let value = match field {
            "password" => Some(entry.password().expose_secret()),
            "username" => Some(entry.username()),
            "url" => Some(entry.url()),
            _ => entry
                .custom_fields()
                .iter()
                .find(|custom| custom.name == field)
                .map(|custom| custom.value.expose_secret()),
        }
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ReferenceError::UnknownField(reference.to_owned()))?;
        Ok((entry, Zeroizing::new(value.to_owned())))
    }

    /// The one Group `name` names among those the pairing reaches: by its UUID, or else by its
    /// path from the root Group as [`ReachedGroup::path`] has it, or [`WHOLE_VAULT`] for the root
    /// Group. A path is matched whole, never resolved step by step, so `..`, an empty step or a
    /// leading `/` names no Group unless one is really called so, and a Group the pairing doesn't
    /// reach (outside its scope, in the Recycle Bin, or Hidden from Agents) is [`Lookup::Unknown`]
    /// as one that doesn't exist is.
    pub fn group(&self, name: &str) -> Result<&ReachedGroup, Lookup> {
        let path = if name == WHOLE_VAULT { "" } else { name };
        self.group_where(|group| match GroupId::from_hex(name) {
            Some(id) => group.id == id,
            None => group.path == path,
        })
    }

    /// The one Group the pairing reaches at `path`, as [`ReachedGroup::path`] has it: where a
    /// Secret reference's path puts a new Entry.
    pub fn group_at(&self, path: &str) -> Result<&ReachedGroup, Lookup> {
        self.group_where(|group| group.path == path)
    }

    fn group_where(
        &self,
        matches: impl Fn(&ReachedGroup) -> bool,
    ) -> Result<&ReachedGroup, Lookup> {
        let mut found = self.groups.iter().filter(|group| matches(group));
        let group = found.next().ok_or(Lookup::Unknown)?;
        if found.next().is_some() {
            return Err(Lookup::Ambiguous);
        }
        Ok(group)
    }

    /// Whether the pairing writes outside its own subgroup: it has the create right and "may
    /// write in its scope". Without the create right it writes nowhere, whatever the switch.
    pub fn writes_in_scope(&self) -> bool {
        self.pairing.can_create() && self.pairing.may_write_in_scope()
    }

    /// Whether the pairing may write an Entry it reads, or create one in a Group it reaches:
    /// `own` says whether that is directly in its own subgroup, and `others` whether it is under
    /// the Agent group but outside its own subgroup, which "may write in its scope" never
    /// reaches, whatever the scope says (decided 2026-12-18 on #223): a Group there may be
    /// another pairing's, or become one's, as a new pairing takes the subgroup of its name.
    /// Whether the write is then allowed, asked or denied is the write decision's
    /// ([`crate::decision`]).
    pub fn may_write(&self, own: bool, others: bool) -> bool {
        self.pairing.can_create() && (own || (self.pairing.may_write_in_scope() && !others))
    }

    /// The path of the pairing's own subgroup from the root Group, ending in `/` as Secret
    /// references go on from it; `None` once it is no longer in the Agent group, or is in the
    /// Recycle Bin or Hidden from Agents, so that nothing is created there.
    pub fn own_path(&self) -> Option<&str> {
        self.own_path.as_deref()
    }

    /// The title of a new Entry at `path`, if `path` is directly in the pairing's own subgroup:
    /// its own subgroup's path, then a title that isn't blank and has no `/`.
    pub fn new_title<'n>(&self, path: &'n str) -> Option<&'n str> {
        path.strip_prefix(self.own_path()?)
            .filter(|title| !title.contains('/') && !title.trim().is_empty())
    }
}

/// The root Group's path where a path is shown or typed on its own, as `pairing add --read`
/// takes it and `pairing list` and a gateway's `whoami` show it: the whole Vault.
pub const WHOLE_VAULT: &str = "/";

/// Why [`group_at_path`] found no single Group.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GroupPathError {
    /// The path has no Group's name in it, as one left empty: only `/` is the whole Vault.
    #[error("a Group path names no Group: give `/` for the whole Vault")]
    Blank,
    #[error("the Vault has no Group at {0}")]
    Unknown(String),
    #[error("more than one Group is at {0}: rename one of them")]
    Ambiguous(String),
    #[error("{0} is in the Recycle Bin, which is never in a Pairing scope")]
    InRecycleBin(String),
    #[error("{0} is Hidden from Agents: no pairing reaches it while it is")]
    HiddenFromAgents(String),
}

/// `group`'s path from the root Group, which it leaves out: the names of the Groups down to it,
/// joined by `/`, and empty for the root Group itself. `None` if the Vault has no such Group.
pub fn group_path(vault: &Vault, group: GroupId) -> Option<String> {
    fn find(at: &Group, group: GroupId, names: &mut Vec<String>) -> bool {
        at.groups().iter().any(|child| {
            names.push(child.name().to_owned());
            if child.id() == group || find(child, group, names) {
                return true;
            }
            names.pop();
            false
        })
    }
    if vault.root().id() == group {
        return Some(String::new());
    }
    let mut names = Vec::new();
    find(vault.root(), group, &mut names).then(|| names.join("/"))
}

/// How a Group of a Pairing scope is shown, as `pairing list` and a gateway's `whoami` show
/// it: its path from the root Group, or [`WHOLE_VAULT`] for the root Group itself. `None` for a
/// Group the pairing can't reach: one the Vault no longer has, one in the Recycle Bin, or one
/// Hidden from Agents.
pub fn scope_group_path(vault: &Vault, group: GroupId) -> Option<String> {
    if !matches!(vault.is_group_in_recycle_bin(group), Ok(false))
        || hidden_group(vault, &AgentSettings::of(vault), group)
    {
        return None;
    }
    let path = group_path(vault, group)?;
    Some(match path.as_str() {
        "" => WHOLE_VAULT.to_owned(),
        _ => path,
    })
}

/// The one Group at `path` from the root Group, as [`group_path`] writes it, and [`WHOLE_VAULT`]
/// for the root Group. Empty steps and spaces around names are ignored, but a path with no name
/// in it other than `/` is refused, so a path left empty never means the whole Vault. A Group in
/// the Recycle Bin is refused, as it is never in a Pairing scope, and so is one Hidden from
/// Agents, which no pairing reaches while it is.
pub fn group_at_path(vault: &Vault, path: &str) -> Result<GroupId, GroupPathError> {
    let names: Vec<&str> = path
        .split('/')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() && path.trim() != WHOLE_VAULT {
        return Err(GroupPathError::Blank);
    }
    let mut at: Vec<&Group> = vec![vault.root()];
    for name in names {
        at = at
            .iter()
            .flat_map(|group| group.groups())
            .filter(|child| child.name() == name)
            .collect();
    }
    let named = || path.trim().to_owned();
    match at.as_slice() {
        [] => Err(GroupPathError::Unknown(named())),
        [group] if matches!(vault.is_group_in_recycle_bin(group.id()), Ok(true)) => {
            Err(GroupPathError::InRecycleBin(named()))
        }
        [group] if hidden_group(vault, &AgentSettings::of(vault), group.id()) => {
            Err(GroupPathError::HiddenFromAgents(named()))
        }
        [group] => Ok(group.id()),
        _ => Err(GroupPathError::Ambiguous(named())),
    }
}

/// Whether `group` is Hidden from Agents: marked so, or below a Group that is, at any depth.
/// `false` for a Group the Vault doesn't have.
pub fn hidden_group(vault: &Vault, settings: &AgentSettings, group: GroupId) -> bool {
    groups_down_to(vault, |at| at.id() == group).is_some_and(|groups| {
        groups
            .iter()
            .any(|at| settings.group_marked_hidden(at.id()))
    })
}

/// Whether `entry` is in a Group Hidden from Agents, whether or not it is marked itself.
pub fn in_hidden_group(vault: &Vault, settings: &AgentSettings, entry: EntryId) -> bool {
    groups_down_to(vault, |at| {
        at.entries().iter().any(|held| held.id() == entry)
    })
    .is_some_and(|groups| {
        groups
            .iter()
            .any(|at| settings.group_marked_hidden(at.id()))
    })
}

/// The Groups from the root Group down to the first one `found` picks, both included; `None`
/// if it picks none.
fn groups_down_to(vault: &Vault, found: impl Fn(&Group) -> bool) -> Option<Vec<&Group>> {
    fn down<'v>(at: &'v Group, found: &impl Fn(&Group) -> bool, path: &mut Vec<&'v Group>) -> bool {
        path.push(at);
        if found(at) || at.groups().iter().any(|child| down(child, found, path)) {
            return true;
        }
        path.pop();
        false
    }
    let mut path = Vec::new();
    down(vault.root(), &found, &mut path).then_some(path)
}

/// The walk down the Vault from its root Group that finds what a pairing reads, and where its
/// own subgroup is.
struct Walk<'v, 'p> {
    vault: &'v Vault,
    settings: &'p AgentSettings,
    pairing: &'p AgentPairing,
    agent_group: Option<GroupId>,
    readable: Vec<Readable<'v>>,
    groups: Vec<ReachedGroup>,
    own_path: Option<String>,
}

impl<'v> Walk<'v, '_> {
    /// Walks `group`, whose path is `parent_path` and its name, or `None` for the root Group,
    /// whose path is empty. `parent_read` says a Group above it is in scope, `in_agent_group`
    /// that one above it is the Agent group, and `in_own` whether the nearest pairing's own
    /// subgroup above it is this pairing's (`Some(true)`), another's (`Some(false)`), or there is
    /// none (`None`).
    fn group(
        &mut self,
        group: &'v Group,
        parent_path: Option<&str>,
        parent_read: bool,
        in_agent_group: bool,
        in_own: Option<bool>,
    ) {
        // Neither the Recycle Bin nor a Group Hidden from Agents is walked into: no pairing
        // reaches them, their subgroups or any of their Entries, nor finds its own subgroup
        // there to create in. Nor is the Group a pairing that needs a new subgroup was made
        // with, by that pairing: an earlier one may hold it (#270).
        if self.vault.recycle_bin() == Some(group.id())
            || self.settings.group_marked_hidden(group.id())
            || self.pairing.left_subgroup() == Some(group.id())
        {
            return;
        }
        let path = match parent_path {
            Some(parent) => format!("{parent}{}/", group.name()),
            None => String::new(),
        };
        // Its own subgroup counts as its own only while it is in the Agent group, as it was
        // made: moved out, it is just another Group.
        let own = in_agent_group && self.pairing.own_subgroup() == Some(group.id());
        // Under the Agent group, the nearest pairing's own subgroup decides for itself and all
        // beneath it, down to the next one: another pairing's own subgroup nested in this one's
        // is that pairing's alone, and this one's nested in another's is this one's.
        let anothers = in_agent_group
            && !own
            && self
                .settings
                .pairings()
                .iter()
                .any(|pairing| pairing.own_subgroup() == Some(group.id()));
        let in_own = match (own, anothers) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => in_own,
        };
        let others =
            in_own != Some(true) && (in_agent_group || self.agent_group == Some(group.id()));
        if own {
            self.own_path = Some(path.clone());
        }
        let read = parent_read || own || self.pairing.scope().contains(&group.id());
        if read {
            self.groups.push(ReachedGroup {
                id: group.id(),
                path: path.strip_suffix('/').unwrap_or_default().to_owned(),
                own,
                others,
            });
            self.readable.extend(
                group
                    .entries()
                    .iter()
                    .filter(|entry| !self.settings.entry_marked_hidden(entry.id()))
                    .map(|entry| Readable {
                        entry,
                        path: format!("{path}{}", entry.title()),
                        own,
                        others,
                    }),
            );
        }
        let in_agent_group = in_agent_group || self.agent_group == Some(group.id());
        for subgroup in group.groups() {
            self.group(subgroup, Some(&path), read, in_agent_group, in_own);
        }
    }
}

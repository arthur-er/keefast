//! The Agent settings a Vault keeps (ADR 0005 update 2026-11-16, ADR 0012, ADR 0016): its Agent
//! group, its Default agent policy, its Agent pairings with their Pairing scopes, Standing
//! approvals ([`crate::standing`]) and "may write in its scope" switches, its Agent access
//! decisions, the Groups and Entries marked Hidden from Agents, and the other marks and lists the
//! Entry editor's Agents section sets on each Entry, Always ask among them.
//!
//! They live in the Vault's custom data under keys of keefast's own, one timed item per
//! setting, so that a Merge keeps the newest of each, as it does tag colours: a decision made on
//! one Approver and a pairing made on another desktop both survive. A Merge never removes an
//! item, so nothing here is ever removed: a forgotten decision is left empty, and a revoked
//! pairing is marked by an item of its own, which outlives any copy of the pairing a Merge
//! brings back.
//!
//! Two copies of a Vault can each make a pairing in the same free Group, or by the same name,
//! and a Merge then brings both together (#270). Which of them keeps the Group, and which the
//! name, is read afresh from the pairings each time, never stored, so every copy agrees without
//! writing anything: the earlier pairing, by when it was made, then by the lower id, each
//! decided apart. A later one holding the same Group
//! [needs a new subgroup](AgentPairing::needs_new_subgroup): it has no own subgroup, and
//! reaches nothing in that Group. A later one with the same name only
//! [needs a new name](AgentPairing::needs_new_name), and keeps its access. Either lasts until
//! the user renames it ([`AgentSettingsExt::rename_merged_pairing`]) or the earlier pairing is
//! revoked.

use std::collections::{BTreeMap, HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use keefast_core::{EntryId, Group, GroupId, Timestamp, Vault};
use keefast_workspace::{EditVaultError, VaultId, Workspace};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::always_allow;
use crate::hosts::normalize_allowed_host;
use crate::programs::is_shell_or_interpreter;
use crate::standing::{self, StandingApprovalItem};

/// The Agent group, as its UUID in hex.
const AGENT_GROUP_KEY: &str = "keefast_AGENT_GROUP";
/// The Default agent policy: `ask` or `deny`. An older keefast may have stored `allow`, always
/// allow, which this one reads as ask and migrates to Standing approvals ([`crate::always_allow`]).
pub(crate) const POLICY_KEY: &str = "keefast_DEFAULT_AGENT_POLICY";
/// Each Agent pairing, under this prefix plus its id, as JSON (see [`StoredPairing`]).
const PAIRING_PREFIX: &str = "keefast_AGENT_PAIRING_";
/// Each revoked Agent pairing, under this prefix plus its id, with its name as the value.
const REVOKED_PREFIX: &str = "keefast_AGENT_REVOKED_PAIRING_";
/// Each pairing's Pairing scope (ADR 0016), under this prefix plus its id: the Groups it was
/// given besides its own subgroup, as a JSON array of their UUIDs in hex, the root Group's for
/// the whole Vault; an empty array once emptied. An item of its own rather than a key in the
/// pairing's JSON, so that a scope changed on one copy of the Vault and the pairing's other
/// settings changed on another both survive a Merge. It replaces the list of the Agent group's
/// subgroups pairings were stored with (`readable` in their JSON), which is read in its place
/// only while the pairing has no such item.
const SCOPE_PREFIX: &str = "keefast_AGENT_SCOPE_";
/// Each Agent access decision, under this prefix plus `<Entry UUID>_<pairing id>_<use>`, where
/// the use is `program:<name>` or `host:<name>`; the value is `allow`, `deny`, or empty once
/// forgotten. One item per decision rather than one per Entry, so that decisions remembered on
/// two Approvers at once both survive a Merge (ADR 0005 update 2026-11-17).
const DECISION_PREFIX: &str = "keefast_AGENT_DECISION_";
/// Each Entry's allowed hosts, under this prefix plus its UUID, as a JSON array of hosts; an
/// empty array once emptied. One item per Entry: the newest list wins a Merge whole.
const HOSTS_PREFIX: &str = "keefast_AGENT_HOSTS_";
/// Each Entry's "Agents may reveal" mark, under this prefix plus its UUID: `true`, or `false`
/// once taken off. One item per Entry, so the newest wins a Merge.
const REVEAL_PREFIX: &str = "keefast_AGENT_REVEAL_";
/// Each Entry's Always ask mark, under this prefix plus its UUID: `true`, or `false` once taken
/// off, as "Agents may reveal" is. Read failing closed, as Hidden from Agents is: any value but
/// `false` and the empty one asks. One item per Entry, so the newest wins a Merge.
const ALWAYS_ASK_PREFIX: &str = "keefast_AGENT_ALWAYS_ASK_";
/// Each pairing's "may write in its scope" switch (ADR 0016 "Writes are narrow unless the user
/// widens them"), under this prefix plus its id: `true`, or `false` once turned off. An item of
/// its own, as the scope is, so that the switch turned on one copy of the Vault and the pairing's
/// other settings changed on another both survive a Merge. Read failing closed, since a wrong
/// value would widen what the pairing writes: any value but exactly `true` is off.
const WRITE_IN_SCOPE_PREFIX: &str = "keefast_AGENT_WRITE_IN_SCOPE_";
/// Each Group marked Hidden from Agents, under this prefix plus its UUID: `true`, or left empty
/// once the mark is cleared, since a Merge never removes an item. Read failing closed: any value
/// but the empty one hides. One item per Group, so the newest wins a Merge. Not per pairing: it
/// keeps the Group out of every pairing's reach.
const HIDDEN_GROUP_PREFIX: &str = "keefast_AGENT_HIDDEN_GROUP_";
/// Each Entry marked Hidden from Agents, under this prefix plus its UUID, as for Groups.
const HIDDEN_ENTRY_PREFIX: &str = "keefast_AGENT_HIDDEN_ENTRY_";

/// What an Agent uses an Entry with: the program `keefast-agent run` starts, by its
/// executable's name, or the host an `http_request` goes to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AgentUse {
    Program(String),
    Host(String),
}

impl AgentUse {
    fn value(&self) -> String {
        match self {
            Self::Program(program) => format!("program:{program}"),
            Self::Host(host) => format!("host:{host}"),
        }
    }

    fn from_value(value: &str) -> Option<Self> {
        if let Some(program) = value.strip_prefix("program:") {
            Some(Self::Program(program.to_owned()))
        } else {
            value
                .strip_prefix("host:")
                .map(|host| Self::Host(host.to_owned()))
        }
    }
}

/// The user's answer to an Agent using an Entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentDecision {
    Allow,
    Deny,
}

impl AgentDecision {
    fn value(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    fn from_value(value: &str) -> Option<Self> {
        match value {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// An Agent access decision a Vault remembers: an Agent pairing using an Entry with a program
/// or host, allowed or denied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAccessDecision {
    pub entry: EntryId,
    pub pairing: AgentPairingId,
    pub agent_use: AgentUse,
    pub decision: AgentDecision,
}

impl AgentAccessDecision {
    /// The decision stored under `key` with `value`, unless it was forgotten or can't be read.
    fn read(key: &str, value: &str) -> Option<Self> {
        let rest = key.strip_prefix(DECISION_PREFIX)?;
        let mut parts = rest.splitn(3, '_');
        let entry = EntryId::from_hex(parts.next()?)?;
        let pairing = AgentPairingId(parts.next()?.to_owned());
        let agent_use = AgentUse::from_value(parts.next()?)?;
        Some(Self {
            entry,
            pairing,
            agent_use,
            decision: AgentDecision::from_value(value)?,
        })
    }
}

fn decision_key(entry: EntryId, pairing: &AgentPairingId, agent_use: &AgentUse) -> String {
    format!(
        "{DECISION_PREFIX}{}_{}_{}",
        entry.to_hex(),
        pairing.0,
        agent_use.value()
    )
}

/// Why Agent settings couldn't be changed. The Vault is unchanged when one is returned.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentSettingsError {
    #[error("an Agent pairing needs a name")]
    PairingNameEmpty,
    #[error("an Agent pairing's name can't have a / in it: it names its subgroup")]
    PairingNameHasSlash,
    #[error("a pairing called {0} exists already")]
    PairingNameTaken(String),
    /// The Group directly in the Agent group that a new pairing would take as its own subgroup,
    /// by its name, is a live pairing's own subgroup, as one the user renamed to that name is:
    /// both would write there (#266). `group` is its path from the root Group.
    #[error(
        "the Group “{group}” is the own subgroup of the pairing “{pairing}”: give this pairing \
         another name, or rename that Group first"
    )]
    SubgroupTaken { group: String, pairing: String },
    #[error("the Vault has no such Agent pairing")]
    PairingNotFound,
    /// A pairing renamed as a Merge left it that has its own subgroup and name already: only
    /// one that [needs a new subgroup](AgentPairing::needs_new_subgroup) or
    /// [a new name](AgentPairing::needs_new_name) is renamed so.
    #[error("this pairing has its own subgroup and name already")]
    NotMergedTwice,
    #[error("the Vault has no Agent group yet: choose one first")]
    NoAgentGroup,
    /// "May write in its scope" turned on for a pairing that doesn't create Entries, for which
    /// it would do nothing.
    #[error(
        "this pairing doesn't create Entries: let it create Entries in its own subgroup first, \
         then let it write in its scope"
    )]
    NoCreateRight,
    /// A Standing approval goes only on a Group the Agent pairing reaches.
    #[error("a Standing approval goes on a Group of the pairing's Pairing scope")]
    NotInPairingScope,
    /// A Standing approval's end is before 1970 or after 9999.
    #[error("a Standing approval ends between 1970 and the end of 9999")]
    EndOutOfRange,
    #[error(
        "{0} can run any program, as a shell or interpreter does: it asks every time, and is \
         never remembered"
    )]
    NeverRemembered(String),
    #[error(
        "{0:?} isn't a host: write a host name such as api.github.com, *. and a domain for its \
         subdomains, or an IP address, without a port"
    )]
    NotAHost(String),
    #[error(transparent)]
    Vault(#[from] EditVaultError),
}

/// What a Vault answers an Agent using an Entry when nothing else does: no Agent access
/// decision and no Standing approval (ADR 0016 "The Default agent policy never allows").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DefaultAgentPolicy {
    /// Ask the user, through an Approver. Until one answers, the use is denied.
    #[default]
    Ask,
    Deny,
}

/// What an older keefast stored for a Default agent policy of always allow.
const ALWAYS_ALLOW: &str = "allow";

impl DefaultAgentPolicy {
    pub(crate) fn value(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }

    /// The policy stored as `value`. One keefast doesn't know, as from a later version, asks,
    /// and so does always allow, which an older keefast stored: it never allows by itself, even
    /// before [`AgentSettingsExt::migrate_always_allow`] has turned it into Standing approvals.
    fn from_value(value: &str) -> Self {
        match value {
            "deny" => Self::Deny,
            _ => Self::Ask,
        }
    }
}

/// An Agent pairing's id: random, never reused, and the same in every copy of the Vault, so a
/// pairing can be renamed and still be known.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentPairingId(String);

impl AgentPairingId {
    fn random() -> Self {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("the OS random number generator is available");
        Self(hex(&bytes))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The id as an item's key holds it.
    pub(crate) fn from_stored(id: &str) -> Self {
        Self(id.to_owned())
    }
}

/// How an Agent pairing's Agent proves itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentCredential {
    /// A bearer token, of which the Vault keeps only the SHA-256 hash, in hex: reading the
    /// Vault file gives no working token. Tokens are long and random, so an unsalted hash is
    /// enough.
    TokenHash(String),
    /// An OAuth client registered with a Headless host. Its tokens stay in that host's own
    /// state (ADR 0005 update 2026-11-16).
    OAuthClient(String),
}

impl AgentCredential {
    /// The credential for `token`, keeping only its hash.
    pub fn token(token: &str) -> Self {
        Self::TokenHash(token_hash(token))
    }

    /// Whether `hash`, a [`token_hash`], is this credential's token's.
    pub fn has_token_hash(&self, hash: &str) -> bool {
        match self {
            Self::TokenHash(held) => hash
                .trim()
                .to_ascii_lowercase()
                .as_bytes()
                .ct_eq(held.as_bytes())
                .into(),
            Self::OAuthClient(_) => false,
        }
    }

    /// Whether `token` is this credential's token.
    pub fn accepts_token(&self, token: &str) -> bool {
        match self {
            Self::TokenHash(hash) => token_hash(token).as_bytes().ct_eq(hash.as_bytes()).into(),
            Self::OAuthClient(_) => false,
        }
    }
}

/// The SHA-256 of `token`, in hex, as the Vault keeps an Agent pairing's token: what a
/// requester sends to name a token without sending it.
pub fn token_hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// What the user chooses when creating an Agent pairing.
#[derive(Debug, Clone)]
pub struct NewAgentPairing {
    pub name: String,
    /// The pairing's own subgroup of the Agent group, which it reads and writes to.
    pub group: GroupId,
    /// The Groups of its Pairing scope besides its own subgroup, anywhere in the Vault: the
    /// root Group for the whole Vault.
    pub scope: Vec<GroupId>,
    /// Whether it may create Entries in its own subgroup.
    pub can_create: bool,
    pub credential: AgentCredential,
    pub kind: PairingKind,
}

/// What a pairing is for (ADR 0015): an Agent, which reaches the Vault through MCP and `run`
/// and `store`, or a Gateway, another program's vault that resolves values through
/// `/gateway/v1/`. A token works only where its kind is accepted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingKind {
    /// The kind of every pairing stored before Gateway pairings existed.
    #[default]
    Agent,
    Gateway,
}

impl PairingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Gateway => "gateway",
        }
    }
}

/// A pairing just created, with its token: the only time the token is known, since the Vault
/// keeps only its hash.
#[derive(Debug)]
pub struct CreatedAgentPairing {
    pub pairing: AgentPairing,
    pub token: Zeroizing<String>,
}

/// The prefix of every token keefast makes, so a leaked one is easy to recognise.
pub const TOKEN_PREFIX: &str = "kfa_";

/// A new random bearer token: 256 bits, in URL-safe base64.
pub(crate) fn new_token() -> Zeroizing<String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).expect("the OS random number generator is available");
    Zeroizing::new(format!(
        "{TOKEN_PREFIX}{}",
        URL_SAFE_NO_PAD.encode(bytes.as_ref())
    ))
}

/// An Agent pairing a Vault keeps.
#[derive(Debug, Clone)]
pub struct AgentPairing {
    id: AgentPairingId,
    stored: StoredPairing,
    /// The Groups of its Pairing scope besides its own subgroup, from its scope item, or from
    /// the subgroups it was stored reading while it has none.
    scope: Vec<GroupId>,
    /// Its "may write in its scope" switch, from its item: off without one.
    writes_in_scope: bool,
    /// The earlier pairing that holds the Group it was made with, read with the others.
    subgroup_held_by: Option<EarlierPairing>,
    /// The earlier pairing that has its name, read with the others.
    name_held_by: Option<EarlierPairing>,
}

/// An earlier live pairing that keeps what a later one, made on another copy of the Vault
/// before a Merge, has too: its own subgroup, or its name (#270). Earlier is by when each was
/// made, then by the lower id, the same on every copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierPairing {
    pub id: AgentPairingId,
    pub name: String,
}

impl AgentPairing {
    pub fn id(&self) -> &AgentPairingId {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.stored.name
    }

    /// The Group it was made with as its own subgroup of the Agent group, or was given since.
    /// While it [needs a new subgroup](Self::needs_new_subgroup) it holds it no longer: what it
    /// reaches goes by [`Self::own_subgroup`], and by [`Self::left_subgroup`].
    pub fn group(&self) -> GroupId {
        self.stored.group
    }

    /// Its own subgroup, which it reads and writes in: `None` while it
    /// [needs a new subgroup](Self::needs_new_subgroup).
    pub fn own_subgroup(&self) -> Option<GroupId> {
        self.subgroup_held_by.is_none().then_some(self.stored.group)
    }

    /// The Group it was made with, while it [needs a new subgroup](Self::needs_new_subgroup):
    /// it reaches nothing there, nor below it, even through its Pairing scope, since an earlier
    /// pairing may hold it.
    pub fn left_subgroup(&self) -> Option<GroupId> {
        self.subgroup_held_by.is_some().then_some(self.stored.group)
    }

    /// The earlier pairing that holds the Group it was made with as its own subgroup, while
    /// one does: until it is renamed into a new subgroup, it has no own subgroup and reaches
    /// nothing in that Group, whatever its Pairing scope says. It isn't revoked, and reaches the
    /// rest of its scope as before.
    pub fn needs_new_subgroup(&self) -> Option<&EarlierPairing> {
        self.subgroup_held_by.as_ref()
    }

    /// The earlier pairing that has its name, while one does. Its access is untouched, its own
    /// subgroup included unless [`Self::needs_new_subgroup`] says otherwise; the name is what
    /// prompts and the audit log tell pairings apart by, so it needs another.
    pub fn needs_new_name(&self) -> Option<&EarlierPairing> {
        self.name_held_by.as_ref()
    }

    /// When it was made, by the clock of the copy of the Vault that made it; `None` for a
    /// pairing made before keefast kept that, which counts as made before every other.
    pub fn created(&self) -> Option<Timestamp> {
        self.stored.created.map(Timestamp::from_unix_seconds)
    }

    /// What orders it among pairings holding one Group or one name: when it was made, then
    /// its id, so every copy of the Vault orders them alike.
    fn made(&self) -> (i64, &AgentPairingId) {
        (self.stored.created.unwrap_or(i64::MIN), &self.id)
    }

    /// The Groups of its Pairing scope besides its own subgroup, anywhere in the Vault, with
    /// their subgroups: the root Group for the whole Vault. Groups since deleted may be among
    /// them; [`PairingScope`](crate::PairingScope) reaches only the ones still there.
    pub fn scope(&self) -> &[GroupId] {
        &self.scope
    }

    pub fn can_create(&self) -> bool {
        self.stored.create
    }

    /// Its "may write in its scope" switch: whether, besides its own subgroup, it may create
    /// Entries in any Group of its Pairing scope and change fields of the Entries there, each
    /// write decided as a use is. It reads as on only with the create right: a switch a Merge
    /// brought back on while the right was off stays off.
    pub fn may_write_in_scope(&self) -> bool {
        self.writes_in_scope && self.can_create()
    }

    pub fn kind(&self) -> PairingKind {
        self.stored.kind
    }

    pub fn credential(&self) -> AgentCredential {
        match (&self.stored.token_sha256, &self.stored.oauth_client) {
            (Some(hash), _) => AgentCredential::TokenHash(hash.clone()),
            (None, Some(client)) => AgentCredential::OAuthClient(client.clone()),
            // A pairing without either, as one edited by hand, accepts no token.
            (None, None) => AgentCredential::TokenHash(String::new()),
        }
    }
}

/// An Agent pairing as JSON in the Vault. Keys a later keefast adds are kept when this one
/// rewrites the pairing.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredPairing {
    name: String,
    #[serde(with = "group_hex")]
    group: GroupId,
    /// The subgroups of the Agent group it read, as pairings were stored before Pairing scopes
    /// had an item of their own; new pairings leave it out.
    #[serde(default, with = "groups_hex", skip_serializing_if = "Vec::is_empty")]
    readable: Vec<GroupId>,
    #[serde(default)]
    create: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth_client: Option<String>,
    /// Absent from pairings stored before Gateway pairings, which read as Agent pairings.
    #[serde(default)]
    kind: PairingKind,
    /// When it was made, in whole seconds since 1970-01-01 UTC. Never changed afterwards, so
    /// which of two pairings holding one Group was made first stays the same (#270). Absent
    /// from pairings stored before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created: Option<i64>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl StoredPairing {
    fn new(pairing: NewAgentPairing, created: Timestamp) -> Self {
        let (token_sha256, oauth_client) = match pairing.credential {
            AgentCredential::TokenHash(hash) => (Some(hash), None),
            AgentCredential::OAuthClient(client) => (None, Some(client)),
        };
        Self {
            name: pairing.name,
            group: pairing.group,
            readable: Vec::new(),
            create: pairing.can_create,
            token_sha256,
            oauth_client,
            kind: pairing.kind,
            created: Some(created.unix_seconds()),
            unknown: Map::new(),
        }
    }
}

mod group_hex {
    use keefast_core::GroupId;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(group: &GroupId, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&group.to_hex())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<GroupId, D::Error> {
        let hex = String::deserialize(deserializer)?;
        GroupId::from_hex(&hex).ok_or_else(|| D::Error::custom("not a Group UUID"))
    }
}

mod groups_hex {
    use keefast_core::GroupId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(groups: &[GroupId], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(groups.iter().map(|group| group.to_hex()))
    }

    /// Group UUIDs that can't be read are left out.
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<GroupId>, D::Error> {
        let hexes = Vec::<String>::deserialize(deserializer)?;
        Ok(hexes
            .iter()
            .filter_map(|hex| GroupId::from_hex(hex))
            .collect())
    }
}

/// The Groups a scope item holds: none when it was left empty, and only the UUIDs that can be
/// read when it was edited by hand.
fn scope_from_value(value: &str) -> Vec<GroupId> {
    serde_json::from_str::<Vec<String>>(value)
        .unwrap_or_default()
        .iter()
        .filter_map(|hex| GroupId::from_hex(hex))
        .collect()
}

fn scope_value(scope: &[GroupId]) -> String {
    let hexes: Vec<String> = scope.iter().map(|group| group.to_hex()).collect();
    serde_json::to_string(&hexes).expect("Group UUIDs are plain JSON")
}

/// `scope` in order, without repeats.
fn tidy_scope(scope: Vec<GroupId>) -> Vec<GroupId> {
    let mut kept = Vec::with_capacity(scope.len());
    for group in scope {
        if !kept.contains(&group) {
            kept.push(group);
        }
    }
    kept
}

/// Whether `group` is below `parent`, at any depth.
fn holds(parent: &Group, group: GroupId) -> bool {
    parent
        .groups()
        .iter()
        .any(|child| child.id() == group || holds(child, group))
}

/// Marks each pairing whose Group an earlier one holds as its own subgroup as needing a new
/// subgroup, and each whose name an earlier one has as needing a new name (#270), the two
/// decided apart: the earliest of the pairings made with one Group keeps it, whatever their
/// names, and the earliest of those with one name keeps that. Earlier is by
/// [`AgentPairing::made`], the same on every copy of the Vault.
fn mark_later_pairings(pairings: &mut [AgentPairing]) {
    let mut order: Vec<usize> = (0..pairings.len()).collect();
    order.sort_by(|a, b| pairings[*a].made().cmp(&pairings[*b].made()));
    let earlier = |at: usize, same: &dyn Fn(&AgentPairing) -> bool| {
        order[..at]
            .iter()
            .map(|earlier| &pairings[*earlier])
            .find(|earlier| same(earlier))
            .map(|earlier| EarlierPairing {
                id: earlier.id.clone(),
                name: earlier.name().to_owned(),
            })
    };
    let marks: Vec<(usize, Option<EarlierPairing>, Option<EarlierPairing>)> = order
        .iter()
        .enumerate()
        .map(|(at, later)| {
            let later_pairing = &pairings[*later];
            (
                *later,
                earlier(at, &|earlier| earlier.group() == later_pairing.group()),
                earlier(at, &|earlier| earlier.name() == later_pairing.name()),
            )
        })
        .collect();
    for (later, subgroup, name) in marks {
        pairings[later].subgroup_held_by = subgroup;
        pairings[later].name_held_by = name;
    }
}

/// A Vault's Agent settings, as read from it at one moment.
#[derive(Debug, Clone)]
pub struct AgentSettings {
    agent_group: Option<GroupId>,
    default_agent_policy: DefaultAgentPolicy,
    pairings: Vec<AgentPairing>,
    decisions: Vec<AgentAccessDecision>,
    allowed_hosts: HashMap<EntryId, Vec<String>>,
    revealable: Vec<EntryId>,
    always_ask: Vec<EntryId>,
    hidden_groups: HashSet<GroupId>,
    hidden_entries: HashSet<EntryId>,
    standing_approvals: Vec<(AgentPairingId, StandingApprovalItem)>,
    /// Whether the Default agent policy is stored as always allow, still to be migrated.
    always_allow: bool,
}

impl AgentSettings {
    /// The Agent settings `vault` keeps.
    pub fn of(vault: &Vault) -> Self {
        let items: BTreeMap<String, String> = vault.custom_data().collect();
        let get = |key: &str| items.get(key).map(String::as_str).unwrap_or_default();
        let agent_group = GroupId::from_hex(get(AGENT_GROUP_KEY))
            .filter(|group| matches!(vault.is_group_in_recycle_bin(*group), Ok(false)));
        let agent_group_holds = |group: GroupId| {
            agent_group
                .and_then(|agents| vault.group(agents))
                .is_some_and(|agents| holds(agents, group))
        };
        let mut pairings: Vec<AgentPairing> = items
            .iter()
            .filter_map(|(key, value)| {
                let id = key.strip_prefix(PAIRING_PREFIX)?;
                if items.contains_key(&format!("{REVOKED_PREFIX}{id}")) {
                    return None;
                }
                // A pairing that can't be read, as one edited by hand, is left out.
                let stored: StoredPairing = serde_json::from_str(value).ok()?;
                // One stored before scopes had an item of their own reaches the subgroups it
                // read while they are in the Agent group, as it always did.
                let scope = match items.get(&format!("{SCOPE_PREFIX}{id}")) {
                    Some(scope) => scope_from_value(scope),
                    None => stored
                        .readable
                        .iter()
                        .copied()
                        .filter(|group| agent_group_holds(*group))
                        .collect(),
                };
                Some(AgentPairing {
                    id: AgentPairingId(id.to_owned()),
                    stored,
                    scope,
                    writes_in_scope: get(&format!("{WRITE_IN_SCOPE_PREFIX}{id}")) == "true",
                    subgroup_held_by: None,
                    name_held_by: None,
                })
            })
            .collect();
        mark_later_pairings(&mut pairings);
        pairings.sort_by(|a, b| a.name().cmp(b.name()).then_with(|| a.id.cmp(&b.id)));
        Self {
            agent_group,
            default_agent_policy: DefaultAgentPolicy::from_value(get(POLICY_KEY)),
            pairings,
            decisions: items
                .iter()
                .filter_map(|(key, value)| AgentAccessDecision::read(key, value))
                .collect(),
            allowed_hosts: items
                .iter()
                .filter_map(|(key, value)| {
                    let entry = EntryId::from_hex(key.strip_prefix(HOSTS_PREFIX)?)?;
                    // A list edited by hand keeps only the hosts that still read as hosts.
                    let hosts: Vec<String> = serde_json::from_str(value).ok()?;
                    let hosts = hosts
                        .iter()
                        .filter_map(|host| normalize_allowed_host(host))
                        .collect();
                    Some((entry, hosts))
                })
                .collect(),
            revealable: items
                .iter()
                .filter(|(_, value)| value.as_str() == "true")
                .filter_map(|(key, _)| EntryId::from_hex(key.strip_prefix(REVEAL_PREFIX)?))
                .collect(),
            always_ask: items
                .iter()
                .filter(|(_, value)| !value.is_empty() && value.as_str() != "false")
                .filter_map(|(key, _)| EntryId::from_hex(key.strip_prefix(ALWAYS_ASK_PREFIX)?))
                .collect(),
            hidden_groups: items
                .iter()
                .filter(|(_, value)| !value.is_empty())
                .filter_map(|(key, _)| GroupId::from_hex(key.strip_prefix(HIDDEN_GROUP_PREFIX)?))
                .collect(),
            hidden_entries: items
                .iter()
                .filter(|(_, value)| !value.is_empty())
                .filter_map(|(key, _)| EntryId::from_hex(key.strip_prefix(HIDDEN_ENTRY_PREFIX)?))
                .collect(),
            standing_approvals: items
                .iter()
                .filter_map(|(key, value)| standing::read(key, value))
                .collect(),
            always_allow: get(POLICY_KEY) == ALWAYS_ALLOW,
        }
    }

    /// Whether the Vault holds a Default agent policy of always allow, as an older keefast
    /// stored it, that [`AgentSettingsExt::migrate_always_allow`] hasn't turned into Standing
    /// approvals yet. It allows nothing meanwhile: [`Self::default_agent_policy`] reads it as ask.
    pub(crate) fn holds_always_allow(&self) -> bool {
        self.always_allow
    }

    /// The Standing approval `pairing` has on `group` itself, if any, whether it has ended or
    /// this version can't read it.
    pub fn standing_approval(
        &self,
        pairing: &AgentPairingId,
        group: GroupId,
    ) -> Option<&StandingApprovalItem> {
        self.standing_approvals(pairing)
            .find(|item| item.group() == group)
    }

    /// `pairing`'s Standing approvals, ended and unreadable ones included, whether or not their
    /// Groups are still in its reach.
    pub fn standing_approvals(
        &self,
        pairing: &AgentPairingId,
    ) -> impl Iterator<Item = &StandingApprovalItem> {
        self.standing_approvals
            .iter()
            .filter(move |(of, _)| of == pairing)
            .map(|(_, item)| item)
    }

    /// The decision remembered for `pairing` using `entry` with `agent_use`, if there is one.
    pub fn decision(
        &self,
        entry: EntryId,
        pairing: &AgentPairingId,
        agent_use: &AgentUse,
    ) -> Option<AgentDecision> {
        self.decisions
            .iter()
            .find(|known| {
                known.entry == entry && &known.pairing == pairing && &known.agent_use == agent_use
            })
            .map(|known| known.decision)
    }

    /// The decisions remembered on `entry`, by pairing, then use.
    pub fn decisions_on(&self, entry: EntryId) -> impl Iterator<Item = &AgentAccessDecision> {
        self.decisions
            .iter()
            .filter(move |decision| decision.entry == entry)
    }

    /// The hosts an `http_request` may send `entry`'s secrets to, as the user wrote them,
    /// normalized; empty when it may send them nowhere.
    pub fn allowed_hosts(&self, entry: EntryId) -> &[String] {
        self.allowed_hosts
            .get(&entry)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Whether `entry` is marked "Agents may reveal": whether `reveal_secret` may hand its
    /// values to a model, each time the user allows it.
    pub fn agents_may_reveal(&self, entry: EntryId) -> bool {
        self.revealable.contains(&entry)
    }

    /// Whether `entry` is marked Always ask: whether every use of it by any pairing asks the
    /// user, whatever a remembered Agent access decision, a Standing approval or the Default
    /// agent policy would say.
    pub fn always_ask(&self, entry: EntryId) -> bool {
        self.always_ask.contains(&entry)
    }

    /// Whether `group` itself is marked Hidden from Agents. A Group below one so marked is out
    /// of reach too: [`PairingScope`](crate::PairingScope) never walks into a marked Group, and
    /// [`hidden_group`](crate::hidden_group) says whether one is.
    pub fn group_marked_hidden(&self, group: GroupId) -> bool {
        self.hidden_groups.contains(&group)
    }

    /// Whether `entry` itself is marked Hidden from Agents. It is out of reach too when its
    /// Group is, which [`in_hidden_group`](crate::in_hidden_group) says.
    pub fn entry_marked_hidden(&self, entry: EntryId) -> bool {
        self.hidden_entries.contains(&entry)
    }

    /// The Agent pairings, revoked ones left out, by name.
    pub fn pairings(&self) -> &[AgentPairing] {
        &self.pairings
    }

    pub fn pairing(&self, id: &AgentPairingId) -> Option<&AgentPairing> {
        self.pairings.iter().find(|pairing| &pairing.id == id)
    }

    /// The pairing `id`, if it is still there and of `kind`.
    pub fn pairing_of_kind(&self, id: &AgentPairingId, kind: PairingKind) -> Option<&AgentPairing> {
        self.pairing(id).filter(|pairing| pairing.kind() == kind)
    }

    /// The Agent pairing whose token is `token`, if one is.
    pub fn pairing_with_token(&self, token: &str) -> Option<&AgentPairing> {
        self.pairings
            .iter()
            .find(|pairing| pairing.credential().accepts_token(token))
    }

    /// The pairing whose token's [`token_hash`] is `hash`, if one is.
    pub fn pairing_with_token_hash(&self, hash: &str) -> Option<&AgentPairing> {
        self.pairings
            .iter()
            .find(|pairing| pairing.credential().has_token_hash(hash))
    }

    /// The Agent pairing an OAuth client registered with a Headless host pairs as, if one does.
    pub fn pairing_with_oauth_client(&self, client: &str) -> Option<&AgentPairing> {
        self.pairings.iter().find(|pairing| {
            matches!(pairing.credential(), AgentCredential::OAuthClient(known) if known == client)
        })
    }

    /// The Group that holds each pairing's own subgroup (ADR 0016): it doesn't decide what a
    /// pairing reaches, its Pairing scope does. `None` when none was chosen, or the one chosen
    /// is gone or in the Recycle Bin, and then no pairing can be made.
    pub fn agent_group(&self) -> Option<GroupId> {
        self.agent_group
    }

    /// The Default agent policy, ask or deny. A Vault an older keefast set to always allow reads
    /// as ask.
    pub fn default_agent_policy(&self) -> DefaultAgentPolicy {
        self.default_agent_policy
    }
}

/// Reading and changing a Vault's Agent settings through the Workspace that holds it unlocked.
/// Each change leaves the Vault with unsaved changes, unless it changes nothing.
pub trait AgentSettingsExt {
    /// The Agent settings of an unlocked Vault; `None` when it is locked or not open.
    fn agent_settings(&self, vault: VaultId) -> Option<AgentSettings>;

    /// Makes `group` the Vault's Agent group.
    fn set_agent_group(&mut self, vault: VaultId, group: GroupId)
    -> Result<(), AgentSettingsError>;

    /// Sets the Default agent policy: ask or deny, since it never allows.
    fn set_default_agent_policy(
        &mut self,
        vault: VaultId,
        policy: DefaultAgentPolicy,
    ) -> Result<(), AgentSettingsError>;

    /// Turns a Default agent policy of always allow, as an older keefast stored it, into
    /// Standing approvals with no end date and the shells box unticked: one for each Agent
    /// pairing on each of the outermost Groups it reaches among its own subgroup and the Groups
    /// of its Pairing scope, where it has no item for that Group yet, dated from when always
    /// allow was stored. The policy becomes ask. Run it whenever a Vault
    /// becomes usable by Agents, on opening it and after each Merge. Whether it changed the
    /// Vault, which then has unsaved changes; once done, it changes nothing.
    fn migrate_always_allow(&mut self, vault: VaultId) -> Result<bool, AgentSettingsError>;

    /// Adds an Agent pairing with a new id. Its name must not be empty.
    fn add_agent_pairing(
        &mut self,
        vault: VaultId,
        pairing: NewAgentPairing,
    ) -> Result<AgentPairing, AgentSettingsError>;

    /// Creates a pairing of `kind` called `name` with a new bearer token, and its own subgroup
    /// of the Agent group by the same name, unless one is there already, such as one a revoked
    /// pairing left. Refused with [`AgentSettingsError::SubgroupTaken`] when the Group of that
    /// name is a live pairing's own subgroup. Its Pairing scope is that subgroup and the Groups
    /// `scope`, anywhere in the Vault. If `can_create`, it creates Entries in its own subgroup
    /// (an Agent) or creates and changes logins there (a Gateway).
    fn create_pairing(
        &mut self,
        vault: VaultId,
        kind: PairingKind,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
    ) -> Result<CreatedAgentPairing, AgentSettingsError>;

    /// Creates an Agent pairing, as [`Self::create_pairing`] does.
    fn create_agent_pairing(
        &mut self,
        vault: VaultId,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
    ) -> Result<CreatedAgentPairing, AgentSettingsError> {
        self.create_pairing(vault, PairingKind::Agent, name, scope, can_create)
    }

    /// Creates a Gateway pairing, as [`Self::create_pairing`] does.
    fn create_gateway_pairing(
        &mut self,
        vault: VaultId,
        name: &str,
        scope: Vec<GroupId>,
        can_write: bool,
    ) -> Result<CreatedAgentPairing, AgentSettingsError> {
        self.create_pairing(vault, PairingKind::Gateway, name, scope, can_write)
    }

    /// Creates an Agent pairing called `name` that proves itself with `credential`, with its own
    /// subgroup as [`Self::create_agent_pairing`] makes one: for a token made and handed over
    /// before the pairing exists, as a pairing request's is.
    fn create_agent_pairing_with(
        &mut self,
        vault: VaultId,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
        credential: AgentCredential,
    ) -> Result<AgentPairing, AgentSettingsError>;

    /// Creates an Agent pairing called `name` for the OAuth client `client`, whose tokens the
    /// Headless host it registered with keeps, with its own subgroup as
    /// [`Self::create_agent_pairing`] makes one.
    fn create_oauth_agent_pairing(
        &mut self,
        vault: VaultId,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
        client: &str,
    ) -> Result<AgentPairing, AgentSettingsError>;

    /// Sets the Groups of a pairing's Pairing scope besides its own subgroup, and whether it
    /// creates Entries. Only what changed is written, so a Merge keeps the scope and the create
    /// right each from the copy that changed it last.
    fn set_agent_pairing_access(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        scope: Vec<GroupId>,
        can_create: bool,
    ) -> Result<(), AgentSettingsError>;

    /// Turns a pairing's "may write in its scope" switch on or off. Only a change is written, as
    /// one item of its own, so the newest wins a Merge.
    fn set_may_write_in_scope(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        on: bool,
    ) -> Result<(), AgentSettingsError>;

    /// Revokes an Agent pairing for good: no copy of the Vault Merged in later brings it back.
    /// The Entries it created stay where they are.
    fn revoke_agent_pairing(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
    ) -> Result<(), AgentSettingsError>;

    /// Renames a pairing a Merge left sharing a Group or a name with an earlier one (#270) to
    /// `name`. One that [needs a new subgroup](AgentPairing::needs_new_subgroup) also gets its
    /// own subgroup by that name, as [`Self::create_pairing`] makes one: the Group directly in
    /// the Agent group by that name if one is there that no other live pairing holds, such as
    /// one the user renamed for it, or else a new one; one that only
    /// [needs a new name](AgentPairing::needs_new_name) keeps its subgroup. Refused, as pairing
    /// is, for a name another live pairing has or a Group another holds, and for a pairing that
    /// needs neither. Its token, scope and rights stay. Leaving a Group, it loses every Standing
    /// approval it has on that Group or below it, and every Agent access decision remembered for
    /// it on an Entry there, so that a scope reaching that Group never brings them back over the
    /// earlier pairing's Entries.
    fn rename_merged_pairing(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        name: &str,
    ) -> Result<AgentPairing, AgentSettingsError>;

    /// Remembers `decision` for `pairing` using `entry` with `agent_use`.
    fn remember_agent_decision(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        pairing: &AgentPairingId,
        agent_use: &AgentUse,
        decision: AgentDecision,
    ) -> Result<(), AgentSettingsError>;

    /// Sets the hosts an `http_request` may send `entry`'s secrets to, and returns them as kept:
    /// normalized, in order, without repeats. Refused whole if one isn't a host.
    fn set_agent_allowed_hosts(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        hosts: &[String],
    ) -> Result<Vec<String>, AgentSettingsError>;

    /// Marks `entry` "Agents may reveal", or takes the mark off.
    fn set_agents_may_reveal(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        may_reveal: bool,
    ) -> Result<(), AgentSettingsError>;

    /// Marks `entry` Always ask, or takes the mark off.
    fn set_always_ask(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        always_ask: bool,
    ) -> Result<(), AgentSettingsError>;

    /// Forgets the decision for `pairing` using `entry` with `agent_use`, so it asks again,
    /// or follows the Default agent policy.
    fn forget_agent_decision(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        pairing: &AgentPairingId,
        agent_use: &AgentUse,
    ) -> Result<(), AgentSettingsError>;

    /// Marks `group` Hidden from Agents, or clears the mark: while marked, no pairing reaches
    /// it, its subgroups or their Entries, whatever its Pairing scope says.
    fn set_group_hidden_from_agents(
        &mut self,
        vault: VaultId,
        group: GroupId,
        hidden: bool,
    ) -> Result<(), AgentSettingsError>;

    /// Marks `entry` Hidden from Agents, or clears the mark: while marked, no pairing reaches
    /// it, whatever its Pairing scope says.
    fn set_entry_hidden_from_agents(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        hidden: bool,
    ) -> Result<(), AgentSettingsError>;
}

impl AgentSettingsExt for Workspace {
    fn agent_settings(&self, vault: VaultId) -> Option<AgentSettings> {
        Some(AgentSettings::of(self.readable_vault(vault)?.vault()))
    }

    fn set_agent_group(
        &mut self,
        vault: VaultId,
        group: GroupId,
    ) -> Result<(), AgentSettingsError> {
        Ok(self.set_vault_custom_data(vault, &[item(AGENT_GROUP_KEY, group.to_hex())])?)
    }

    fn set_default_agent_policy(
        &mut self,
        vault: VaultId,
        policy: DefaultAgentPolicy,
    ) -> Result<(), AgentSettingsError> {
        Ok(self.set_vault_custom_data(vault, &[item(POLICY_KEY, policy.value())])?)
    }

    fn migrate_always_allow(&mut self, vault: VaultId) -> Result<bool, AgentSettingsError> {
        always_allow::migrate(self, vault)
    }

    fn add_agent_pairing(
        &mut self,
        vault: VaultId,
        pairing: NewAgentPairing,
    ) -> Result<AgentPairing, AgentSettingsError> {
        if pairing.name.trim().is_empty() {
            return Err(AgentSettingsError::PairingNameEmpty);
        }
        let id = AgentPairingId::random();
        let scope = tidy_scope(pairing.scope.clone());
        let stored = StoredPairing::new(pairing, self.now());
        let json = serde_json::to_string(&stored).expect("a pairing is plain JSON");
        self.set_vault_custom_data(
            vault,
            &[
                item(format!("{PAIRING_PREFIX}{}", id.0), json),
                item(format!("{SCOPE_PREFIX}{}", id.0), scope_value(&scope)),
            ],
        )?;
        let made = AgentPairing {
            id,
            stored,
            scope,
            writes_in_scope: false,
            subgroup_held_by: None,
            name_held_by: None,
        };
        // Read back with the Vault's other pairings, it may share a Group with one already, as
        // one added in a Group a pairing holds does.
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        Ok(settings.pairing(&made.id).cloned().unwrap_or(made))
    }

    fn create_pairing(
        &mut self,
        vault: VaultId,
        kind: PairingKind,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
    ) -> Result<CreatedAgentPairing, AgentSettingsError> {
        let token = new_token();
        let pairing = pair_in_subgroup(
            self,
            vault,
            InSubgroup {
                name,
                scope,
                can_create,
                credential: AgentCredential::token(&token),
                kind,
            },
        )?;
        Ok(CreatedAgentPairing { pairing, token })
    }

    fn create_agent_pairing_with(
        &mut self,
        vault: VaultId,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
        credential: AgentCredential,
    ) -> Result<AgentPairing, AgentSettingsError> {
        pair_in_subgroup(
            self,
            vault,
            InSubgroup {
                name,
                scope,
                can_create,
                credential,
                kind: PairingKind::Agent,
            },
        )
    }

    fn create_oauth_agent_pairing(
        &mut self,
        vault: VaultId,
        name: &str,
        scope: Vec<GroupId>,
        can_create: bool,
        client: &str,
    ) -> Result<AgentPairing, AgentSettingsError> {
        pair_in_subgroup(
            self,
            vault,
            InSubgroup {
                name,
                scope,
                can_create,
                credential: AgentCredential::OAuthClient(client.to_owned()),
                // OAuth only ever makes Agent pairings (ADR 0015).
                kind: PairingKind::Agent,
            },
        )
    }

    fn set_agent_pairing_access(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        scope: Vec<GroupId>,
        can_create: bool,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        let pairing = settings
            .pairing(pairing)
            .ok_or(AgentSettingsError::PairingNotFound)?;
        let scope = tidy_scope(scope);
        let mut items = Vec::new();
        let mut stored = pairing.stored.clone();
        stored.create = can_create;
        if scope != pairing.scope {
            items.push(item(
                format!("{SCOPE_PREFIX}{}", pairing.id.0),
                scope_value(&scope),
            ));
            // An older keefast ignores the scope item and reads the subgroup list a pairing was
            // stored with: a Group taken out of the scope leaves the list too, so that it never
            // reaches more than was left. None is added, so it never reaches more than before.
            stored.readable.retain(|group| scope.contains(group));
            // A Standing approval on a Group the narrower scope no longer reaches is left empty,
            // so a later wider scope doesn't bring it back. One on a Group out of reach already,
            // as one in the Recycle Bin, isn't this change's to remove: it answers again once
            // its Group is back.
            let open = self
                .readable_vault(vault)
                .ok_or(EditVaultError::VaultNotOpen)?;
            let narrowed = AgentPairing {
                scope: scope.clone(),
                ..pairing.clone()
            };
            let reaches = |pairing: &AgentPairing, group: GroupId| {
                standing::reaches_group(open.vault(), pairing, settings.agent_group, group)
            };
            items.extend(
                settings
                    .standing_approvals(&pairing.id)
                    .map(StandingApprovalItem::group)
                    .filter(|group| reaches(pairing, *group) && !reaches(&narrowed, *group))
                    .map(|group| standing::removed_item(&pairing.id, group)),
            );
        }
        if stored.create != pairing.stored.create || stored.readable != pairing.stored.readable {
            let json = serde_json::to_string(&stored).expect("a pairing is plain JSON");
            items.push(item(format!("{PAIRING_PREFIX}{}", pairing.id.0), json));
        }
        // Without the create right, "may write in its scope" does nothing: it is turned off with
        // it. Giving the right writes it off again then, stamped now even over an item that
        // reads off already, whose older time would lose a Merge to a copy that turned the
        // switch on since; so the user turns it on knowingly, never a Merge. That holds against
        // copies whose clocks agree with this one, as for every timed item: one whose clock runs
        // ahead, or that changed the switch within a second or two, can still win the Merge.
        let switch = format!("{WRITE_IN_SCOPE_PREFIX}{}", pairing.id.0);
        let given = can_create && !pairing.stored.create;
        if (!can_create && pairing.writes_in_scope) || given {
            items.push(item(switch.clone(), false.to_string()));
        }
        if !items.is_empty() {
            let stamped: &[&str] = if given { &[&switch] } else { &[] };
            self.set_vault_custom_data_stamping(vault, &items, stamped)?;
        }
        Ok(())
    }

    fn set_may_write_in_scope(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        on: bool,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        let pairing = settings
            .pairing(pairing)
            .ok_or(AgentSettingsError::PairingNotFound)?;
        // Turning it off is always taken, so a pairing that lost the create right can still be
        // cleared of it.
        if on && !pairing.can_create() {
            return Err(AgentSettingsError::NoCreateRight);
        }
        // Never turned on and still not: nothing to write.
        if pairing.writes_in_scope == on {
            return Ok(());
        }
        let key = format!("{WRITE_IN_SCOPE_PREFIX}{}", pairing.id.0);
        Ok(self.set_vault_custom_data(vault, &[item(key, on.to_string())])?)
    }

    fn revoke_agent_pairing(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        let pairing = settings
            .pairing(pairing)
            .ok_or(AgentSettingsError::PairingNotFound)?;
        // Its Standing approvals are left empty too, so none outlives it, though no later pairing
        // could take them on: ids are never reused.
        let mut items = standing::removed_items(&settings.standing_approvals, &pairing.id);
        items.push(item(
            format!("{REVOKED_PREFIX}{}", pairing.id.0),
            pairing.name(),
        ));
        Ok(self.set_vault_custom_data(vault, &items)?)
    }

    fn rename_merged_pairing(
        &mut self,
        vault: VaultId,
        pairing: &AgentPairingId,
        name: &str,
    ) -> Result<AgentPairing, AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        let pairing = settings
            .pairing(pairing)
            .ok_or(AgentSettingsError::PairingNotFound)?;
        if pairing.needs_new_subgroup().is_none() && pairing.needs_new_name().is_none() {
            return Err(AgentSettingsError::NotMergedTwice);
        }
        let name = name.trim();
        let open = self
            .readable_vault(vault)
            .ok_or(EditVaultError::VaultNotOpen)?
            .vault();
        let mut stored = pairing.stored.clone();
        stored.name = name.to_owned();
        let mut items = Vec::new();
        match pairing.left_subgroup() {
            None => check_name(&settings, name, Some(&pairing.id))?,
            Some(left) => {
                let found = own_subgroup_for(open, name, settings.agent_group, Some(&pairing.id))?;
                items.extend(left_behind(open, &settings, pairing, left));
                let agent_group = settings
                    .agent_group
                    .ok_or(AgentSettingsError::NoAgentGroup)?;
                stored.group = match found {
                    Some(group) => group,
                    None => self.create_group(vault, agent_group, name)?,
                };
            }
        }
        let json = serde_json::to_string(&stored).expect("a pairing is plain JSON");
        items.push(item(format!("{PAIRING_PREFIX}{}", pairing.id.0), json));
        self.set_vault_custom_data(vault, &items)?;
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        settings
            .pairing(&pairing.id)
            .cloned()
            .ok_or(AgentSettingsError::PairingNotFound)
    }

    fn remember_agent_decision(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        pairing: &AgentPairingId,
        agent_use: &AgentUse,
        decision: AgentDecision,
    ) -> Result<(), AgentSettingsError> {
        if let AgentUse::Program(program) = agent_use
            && is_shell_or_interpreter(program)
        {
            return Err(AgentSettingsError::NeverRemembered(program.clone()));
        }
        let key = decision_key(entry, pairing, agent_use);
        Ok(self.set_vault_custom_data(vault, &[item(key, decision.value())])?)
    }

    fn set_agent_allowed_hosts(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        hosts: &[String],
    ) -> Result<Vec<String>, AgentSettingsError> {
        let mut kept: Vec<String> = Vec::with_capacity(hosts.len());
        for host in hosts {
            let host = normalize_allowed_host(host)
                .ok_or_else(|| AgentSettingsError::NotAHost(host.clone()))?;
            if !kept.contains(&host) {
                kept.push(host);
            }
        }
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        // Never set and still empty: nothing to write.
        if kept.as_slice() != settings.allowed_hosts(entry) {
            let key = format!("{HOSTS_PREFIX}{}", entry.to_hex());
            let json = serde_json::to_string(&kept).expect("hosts are plain JSON");
            self.set_vault_custom_data(vault, &[item(key, json)])?;
        }
        Ok(kept)
    }

    fn set_agents_may_reveal(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        may_reveal: bool,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        // Never marked and still not: nothing to write.
        if settings.agents_may_reveal(entry) != may_reveal {
            let key = format!("{REVEAL_PREFIX}{}", entry.to_hex());
            self.set_vault_custom_data(vault, &[item(key, may_reveal.to_string())])?;
        }
        Ok(())
    }

    fn set_always_ask(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        always_ask: bool,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        // Never marked and still not: nothing to write.
        if settings.always_ask(entry) != always_ask {
            let key = format!("{ALWAYS_ASK_PREFIX}{}", entry.to_hex());
            self.set_vault_custom_data(vault, &[item(key, always_ask.to_string())])?;
        }
        Ok(())
    }

    fn forget_agent_decision(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        pairing: &AgentPairingId,
        agent_use: &AgentUse,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        // Never remembered: nothing to leave empty.
        if settings.decision(entry, pairing, agent_use).is_none() {
            return Ok(());
        }
        let key = decision_key(entry, pairing, agent_use);
        Ok(self.set_vault_custom_data(vault, &[item(key, "")])?)
    }

    fn set_group_hidden_from_agents(
        &mut self,
        vault: VaultId,
        group: GroupId,
        hidden: bool,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        // Never marked and still not: nothing to write.
        if settings.group_marked_hidden(group) == hidden {
            return Ok(());
        }
        let key = format!("{HIDDEN_GROUP_PREFIX}{}", group.to_hex());
        Ok(self.set_vault_custom_data(vault, &[item(key, hidden_value(hidden))])?)
    }

    fn set_entry_hidden_from_agents(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        hidden: bool,
    ) -> Result<(), AgentSettingsError> {
        let settings = self
            .agent_settings(vault)
            .ok_or(EditVaultError::VaultNotOpen)?;
        if settings.entry_marked_hidden(entry) == hidden {
            return Ok(());
        }
        let key = format!("{HIDDEN_ENTRY_PREFIX}{}", entry.to_hex());
        Ok(self.set_vault_custom_data(vault, &[item(key, hidden_value(hidden))])?)
    }
}

/// A Hidden from Agents item's value: `true`, or empty once the mark is cleared.
fn hidden_value(hidden: bool) -> &'static str {
    if hidden { "true" } else { "" }
}

/// A pairing to add in its own subgroup: a [`NewAgentPairing`] whose subgroup is named after it.
struct InSubgroup<'a> {
    name: &'a str,
    scope: Vec<GroupId>,
    can_create: bool,
    credential: AgentCredential,
    kind: PairingKind,
}

/// Adds `pairing`, and its own subgroup of the Agent group by the same name, unless a Group
/// directly in the Agent group has that name already, such as one a revoked pairing left: the
/// new pairing takes that Group, with the Entries in it, as its own subgroup.
///
/// A Group with that name that is a live pairing's own subgroup, of either kind, is never
/// taken: a pairing holds its own subgroup by id, so the user may have renamed it to that name,
/// and two pairings would then write in one subgroup (#266). The pairing is refused, naming the
/// pairing that holds the Group, and nothing is written, rather than made in a second Group
/// under another name.
fn pair_in_subgroup(
    workspace: &mut Workspace,
    vault: VaultId,
    pairing: InSubgroup<'_>,
) -> Result<AgentPairing, AgentSettingsError> {
    let InSubgroup {
        name,
        scope,
        can_create,
        credential,
        kind,
    } = pairing;
    let name = name.trim();
    let open = workspace
        .readable_vault(vault)
        .ok_or(EditVaultError::VaultNotOpen)?
        .vault();
    let agent_group = AgentSettings::of(open).agent_group();
    let found = own_subgroup_for(open, name, agent_group, None)?;
    let agent_group = agent_group.ok_or(AgentSettingsError::NoAgentGroup)?;
    let group = match found {
        Some(group) => group,
        None => workspace.create_group(vault, agent_group, name)?,
    };
    workspace.add_agent_pairing(
        vault,
        NewAgentPairing {
            name: name.to_owned(),
            group,
            scope,
            can_create,
            credential,
            kind,
        },
    )
}

/// The Group a new pairing called `name` (trimmed) would take as its own subgroup in
/// `agent_group`, if one is there already, or `None` when it would make one. Refused for anything
/// [`AgentSettingsExt::create_pairing`] refuses besides a missing Agent group: the name, or a live
/// pairing holding that Group. `agent_group` is `None` for a Group not made yet, which has no
/// subgroups. `moving` is the pairing to be given that Group, if it is one the Vault has
/// already: its own name and Group don't count against it. It changes nothing, so a caller
/// that makes the Agent group first can check before.
pub(crate) fn own_subgroup_for(
    vault: &Vault,
    name: &str,
    agent_group: Option<GroupId>,
    moving: Option<&AgentPairingId>,
) -> Result<Option<GroupId>, AgentSettingsError> {
    let name = name.trim();
    let settings = AgentSettings::of(vault);
    check_name(&settings, name, moving)?;
    let others = || {
        settings
            .pairings()
            .iter()
            .filter(|pairing| Some(pairing.id()) != moving)
    };
    let named: Vec<GroupId> = agent_group
        .and_then(|group| vault.group(group))
        .map(|group| group.groups().iter())
        .into_iter()
        .flatten()
        .filter(|child| child.name() == name)
        .map(Group::id)
        .collect();
    let holder = others().find(|pairing| named.contains(&pairing.group()));
    if let Some(holder) = holder {
        return Err(AgentSettingsError::SubgroupTaken {
            group: crate::scope::group_path(vault, holder.group()).unwrap_or_else(|| name.into()),
            pairing: holder.name().to_owned(),
        });
    }
    Ok(named.first().copied())
}

/// The items that empty what `pairing` leaves behind in `left`, the Group it was made with,
/// when it moves to a new subgroup: its Standing approvals on `left` and every Group below it,
/// and the Agent access decisions remembered for it on the Entries there. A scope that reaches
/// `left`, such as the whole Agent group, would otherwise bring them back over the earlier
/// pairing's Entries, unasked.
fn left_behind(
    vault: &Vault,
    settings: &AgentSettings,
    pairing: &AgentPairing,
    left: GroupId,
) -> Vec<(String, String)> {
    fn walk(group: &Group, groups: &mut HashSet<GroupId>, entries: &mut HashSet<EntryId>) {
        groups.insert(group.id());
        entries.extend(group.entries().iter().map(|entry| entry.id()));
        for child in group.groups() {
            walk(child, groups, entries);
        }
    }
    let mut groups = HashSet::from([left]);
    let mut entries = HashSet::new();
    if let Some(group) = vault.group(left) {
        walk(group, &mut groups, &mut entries);
    }
    let approvals = settings
        .standing_approvals(&pairing.id)
        .map(StandingApprovalItem::group)
        .filter(|group| groups.contains(group))
        .map(|group| standing::removed_item(&pairing.id, group));
    let decisions = settings
        .decisions
        .iter()
        .filter(|known| known.pairing == pairing.id && entries.contains(&known.entry))
        .map(|known| item(decision_key(known.entry, &pairing.id, &known.agent_use), ""));
    approvals.chain(decisions).collect()
}

/// Refuses `name` for a pairing as pairing does: empty, with a `/`, or another live pairing's,
/// `moving`'s own aside, when it is the pairing to be renamed.
fn check_name(
    settings: &AgentSettings,
    name: &str,
    moving: Option<&AgentPairingId>,
) -> Result<(), AgentSettingsError> {
    if name.is_empty() {
        return Err(AgentSettingsError::PairingNameEmpty);
    }
    if name.contains('/') {
        return Err(AgentSettingsError::PairingNameHasSlash);
    }
    if settings
        .pairings()
        .iter()
        .any(|pairing| Some(pairing.id()) != moving && pairing.name() == name)
    {
        return Err(AgentSettingsError::PairingNameTaken(name.to_owned()));
    }
    Ok(())
}

fn item(key: impl Into<String>, value: impl Into<String>) -> (String, String) {
    (key.into(), value.into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

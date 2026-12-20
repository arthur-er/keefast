//! A Vault's Agent settings (ADR 0012, ADR 0016), kept in its Vault file: the Agent group, which
//! holds each pairing's own subgroup, the Default agent policy, ask or always deny, and the Agent
//! and Gateway pairings with their Pairing scopes, any Groups of the Vault up to the whole Vault.
//! A pairing's token is shown once, in the reply to the command that creates it; the Vault keeps
//! only its hash, and no other command returns it.
//!
//! The Entry editor's Agents section shows and changes the Agent access decisions remembered
//! for an Entry, by program (`keefast-agent run`) or host (`http_request`), whether allowed
//! ahead of time here or remembered at an Approver's prompt, and the hosts `http_request` may
//! send the Entry's secrets to. Both reach every host serving the Vault through the Vault file.
//! They live in the Vault's custom data, not in the Entry, so changing them makes no Entry
//! history.

use keefast_agent::{
    AgentDecision, AgentPairing, AgentSettings, AgentSettingsExt, AgentUse, DefaultAgentPolicy,
    PairingKind, pairings_reading,
};
use keefast_core::{Group, Vault};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::Core;
use crate::dto::{EntryId, GroupId, VaultId};
use crate::error::{ApiError, ApiResult};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_agent_settings,
            set_agent_group,
            set_default_agent_policy,
            create_agent_pairing,
            create_gateway_pairing,
            set_agent_pairing_access,
            set_pairing_writes_in_scope,
            revoke_agent_pairing,
            give_pairing_new_subgroup,
            get_entry_agent_access,
            remember_agent_decision,
            forget_agent_decision,
            set_entry_allowed_hosts,
            set_entry_agents_may_reveal,
            set_entry_always_ask,
            get_vault_agent_activity,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// A Group a Pairing scope can hold: any Group of the Vault outside the Recycle Bin.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScopeGroup {
    pub id: GroupId,
    pub name: String,
    /// Its path from the root Group, which it leaves out, as Secret references start: empty
    /// for the root Group itself, the whole Vault.
    pub path: String,
    /// How far below the root Group it is: 0 for the root Group.
    pub depth: u32,
}

/// What a pairing is for (ADR 0015): an Agent, reaching the Vault through MCP, or a Gateway,
/// another program's vault resolving values through `/gateway/v1/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentPairingKind {
    Agent,
    Gateway,
}

impl From<PairingKind> for AgentPairingKind {
    fn from(kind: PairingKind) -> Self {
        match kind {
            PairingKind::Agent => Self::Agent,
            PairingKind::Gateway => Self::Gateway,
        }
    }
}

/// An Agent or Gateway pairing, without its token.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentPairingView {
    pub id: String,
    pub name: String,
    /// Its own subgroup of the Agent group, which it always reads; while it needs a new
    /// subgroup, the Group it was made with, which it reaches nothing in.
    pub group: GroupId,
    /// Set while an earlier pairing holds its own subgroup or its name, as a Merge of two
    /// copies of the Vault that each paired into one Group leaves it (#270): it reaches nothing
    /// in that Group until it is given a new subgroup.
    pub needs_new_subgroup: Option<NeedsNewSubgroupView>,
    /// The Groups of its Pairing scope besides its own subgroup, anywhere in the Vault: the
    /// root Group for the whole Vault.
    pub scope: Vec<GroupId>,
    /// Whether it creates Entries in its own subgroup, and sets their fields: for a Gateway
    /// pairing, whether it creates and changes logins there.
    pub can_create: bool,
    /// Its "may write in its scope" switch: whether it also creates Entries in, and changes
    /// those of, any Group of its scope. It writes nothing without `can_create`, whatever this
    /// says.
    pub may_write_in_scope: bool,
}

impl AgentPairingView {
    pub(crate) fn of(pairing: &AgentPairing) -> Self {
        Self {
            id: pairing.id().as_str().to_owned(),
            name: pairing.name().to_owned(),
            group: pairing.group().into(),
            needs_new_subgroup: pairing
                .needs_new_subgroup()
                .map(|needs| NeedsNewSubgroupView {
                    earlier: needs.earlier_name.clone(),
                    same_subgroup: needs.same_subgroup,
                }),
            scope: pairing.scope().iter().copied().map(Into::into).collect(),
            can_create: pairing.can_create(),
            may_write_in_scope: pairing.may_write_in_scope(),
        }
    }
}

/// Why a pairing needs a new subgroup: the earlier pairing that keeps the Group and the name.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NeedsNewSubgroupView {
    /// The earlier pairing's name.
    pub earlier: String,
    /// Whether the earlier pairing holds the same Group as its own subgroup; otherwise it has
    /// the same name.
    pub same_subgroup: bool,
}

/// The Default agent policy, applied when nothing else answers an Agent's use of an Entry. It
/// never allows (ADR 0016): unattended use comes only from a Standing approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentPolicy {
    Ask,
    AlwaysDeny,
}

impl From<DefaultAgentPolicy> for AgentPolicy {
    fn from(policy: DefaultAgentPolicy) -> Self {
        match policy {
            DefaultAgentPolicy::Ask => Self::Ask,
            DefaultAgentPolicy::Deny => Self::AlwaysDeny,
        }
    }
}

impl From<AgentPolicy> for DefaultAgentPolicy {
    fn from(policy: AgentPolicy) -> Self {
        match policy {
            AgentPolicy::Ask => Self::Ask,
            AgentPolicy::AlwaysDeny => Self::Deny,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentSettingsView {
    pub agent_group: Option<GroupId>,
    pub agent_group_name: Option<String>,
    pub default_agent_policy: AgentPolicy,
    /// The Groups a Pairing scope can hold, in tree order from the root Group: every Group
    /// outside the Recycle Bin.
    pub groups: Vec<ScopeGroup>,
    /// The Agent pairings, without revoked ones, in the order they were made.
    pub pairings: Vec<AgentPairingView>,
    /// The Gateway pairings, listed apart: without revoked ones, in the order they were made.
    pub gateways: Vec<AgentPairingView>,
    /// The Groups marked Hidden from Agents. No pairing reaches them, the Groups below them or
    /// their Entries, whatever its Pairing scope says.
    pub hidden_groups: Vec<GroupId>,
}

/// A pairing just created, with its bearer token: the only time anyone sees it.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreatedAgentPairing {
    pub pairing: AgentPairingView,
    pub token: String,
}

fn view(vault: &Vault) -> AgentSettingsView {
    let settings = AgentSettings::of(vault);
    let agent_group = settings.agent_group().and_then(|id| vault.group(id));
    AgentSettingsView {
        agent_group: agent_group.map(|group| group.id().into()),
        agent_group_name: agent_group.map(|group| group.name().to_owned()),
        default_agent_policy: settings.default_agent_policy().into(),
        groups: scope_groups(vault),
        pairings: of_kind(&settings, PairingKind::Agent),
        gateways: of_kind(&settings, PairingKind::Gateway),
        hidden_groups: hidden_groups(vault, &settings),
    }
}

/// The Groups marked Hidden from Agents, in tree order from the root Group.
fn hidden_groups(vault: &Vault, settings: &AgentSettings) -> Vec<GroupId> {
    fn walk(settings: &AgentSettings, group: &Group, out: &mut Vec<GroupId>) {
        if settings.group_marked_hidden(group.id()) {
            out.push(group.id().into());
        }
        for child in group.groups() {
            walk(settings, child, out);
        }
    }
    let mut out = Vec::new();
    walk(settings, vault.root(), &mut out);
    out
}

/// Every Group outside the Recycle Bin, in tree order from the root Group.
fn scope_groups(vault: &Vault) -> Vec<ScopeGroup> {
    fn walk(vault: &Vault, group: &Group, path: &str, depth: u32, out: &mut Vec<ScopeGroup>) {
        if vault.recycle_bin() == Some(group.id()) {
            return;
        }
        out.push(ScopeGroup {
            id: group.id().into(),
            name: group.name().to_owned(),
            path: path.to_owned(),
            depth,
        });
        for child in group.groups() {
            let child_path = match path {
                "" => child.name().to_owned(),
                _ => format!("{path}/{}", child.name()),
            };
            walk(vault, child, &child_path, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(vault, vault.root(), "", 0, &mut out);
    out
}

fn of_kind(settings: &AgentSettings, kind: PairingKind) -> Vec<AgentPairingView> {
    settings
        .pairings()
        .iter()
        .filter(|pairing| pairing.kind() == kind)
        .map(AgentPairingView::of)
        .collect()
}

/// The pairing whose id is `id`, among the Vault's.
fn pairing(settings: &AgentSettings, id: &str) -> ApiResult<AgentPairing> {
    settings
        .pairings()
        .iter()
        .find(|pairing| pairing.id().as_str() == id)
        .cloned()
        .ok_or_else(|| ApiError::invalid("This Agent pairing was revoked."))
}

fn groups(ids: &[GroupId]) -> ApiResult<Vec<keefast_core::GroupId>> {
    ids.iter().map(GroupId::resolve).collect()
}

#[tauri::command]
#[specta::specta]
pub async fn get_agent_settings(core: Core<'_>, vault: VaultId) -> ApiResult<AgentSettingsView> {
    core.read(|workspace| {
        let id = vault.resolve_open(workspace)?;
        let open = workspace
            .readable_vault(id)
            .ok_or_else(ApiError::vault_not_found)?;
        Ok(view(open.vault()))
    })
}

/// Makes the Group the Vault's Agent group, which holds each pairing's own subgroup.
#[tauri::command]
#[specta::specta]
pub async fn set_agent_group(core: Core<'_>, vault: VaultId, group: GroupId) -> ApiResult<()> {
    let (vault, group) = core
        .read(|workspace| Ok::<_, ApiError>((vault.resolve_open(workspace)?, group.resolve()?)))?;
    core.update(|workspace| workspace.set_agent_group(vault, group))?;
    core.autosave();
    Ok(())
}

/// Sets the Default agent policy: ask, or always deny. There is no always allow: a pairing works
/// unattended under its Standing approvals.
#[tauri::command]
#[specta::specta]
pub async fn set_default_agent_policy(
    core: Core<'_>,
    vault: VaultId,
    policy: AgentPolicy,
) -> ApiResult<()> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| workspace.set_default_agent_policy(vault, policy.into()))?;
    core.autosave();
    Ok(())
}

/// Pairs an Agent called `name`, with its own subgroup of the Agent group by that name, whose
/// Pairing scope also holds the Groups `scope`, anywhere in the Vault (the root Group for the
/// whole Vault), and which creates Entries in its subgroup if `can_create`. The reply has its
/// token, which no command returns again.
#[tauri::command]
#[specta::specta]
pub async fn create_agent_pairing(
    core: Core<'_>,
    vault: VaultId,
    name: String,
    scope: Vec<GroupId>,
    can_create: bool,
) -> ApiResult<CreatedAgentPairing> {
    create_pairing(core, vault, PairingKind::Agent, name, scope, can_create)
}

/// Pairs a Gateway called `name` (ADR 0015), such as agentes-chat, with its own subgroup of the
/// Agent group by that name, whose Pairing scope also holds the Groups `scope`, and which
/// creates and changes logins in its own subgroup if `can_write`. The reply has its token,
/// which no command returns again. Only this makes a Gateway pairing: OAuth never does.
#[tauri::command]
#[specta::specta]
pub async fn create_gateway_pairing(
    core: Core<'_>,
    vault: VaultId,
    name: String,
    scope: Vec<GroupId>,
    can_write: bool,
) -> ApiResult<CreatedAgentPairing> {
    create_pairing(core, vault, PairingKind::Gateway, name, scope, can_write)
}

/// Pairs a pairing of `kind`, for [`create_agent_pairing`] and [`create_gateway_pairing`].
fn create_pairing(
    core: Core<'_>,
    vault: VaultId,
    kind: PairingKind,
    name: String,
    scope: Vec<GroupId>,
    can_create: bool,
) -> ApiResult<CreatedAgentPairing> {
    let scope = groups(&scope)?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    let created =
        core.update(|workspace| workspace.create_pairing(vault, kind, &name, scope, can_create))?;
    core.autosave();
    Ok(CreatedAgentPairing {
        pairing: AgentPairingView::of(&created.pairing),
        token: created.token.as_str().to_owned(),
    })
}

/// Sets the Groups of a pairing's Pairing scope besides its own subgroup, anywhere in the Vault
/// (the root Group for the whole Vault), and whether it creates Entries in its own subgroup.
#[tauri::command]
#[specta::specta]
pub async fn set_agent_pairing_access(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
    scope: Vec<GroupId>,
    can_create: bool,
) -> ApiResult<()> {
    let scope = groups(&scope)?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = self::pairing(&settings, &pairing)?;
        workspace
            .set_agent_pairing_access(vault, pairing.id(), scope, can_create)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Turns an Agent or Gateway pairing's "may write in its scope" switch on or off: whether,
/// besides its own subgroup, it creates Entries in and changes those of any Group of its scope.
#[tauri::command]
#[specta::specta]
pub async fn set_pairing_writes_in_scope(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
    on: bool,
) -> ApiResult<()> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = self::pairing(&settings, &pairing)?;
        workspace
            .set_may_write_in_scope(vault, pairing.id(), on)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Revokes an Agent or Gateway pairing: its token is refused from now on. Its subgroup and
/// Entries stay. Ask the user first.
#[tauri::command]
#[specta::specta]
pub async fn revoke_agent_pairing(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
) -> ApiResult<()> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = self::pairing(&settings, &pairing)?;
        workspace
            .revoke_agent_pairing(vault, pairing.id())
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Gives a pairing that needs a new subgroup the name `name` and its own subgroup by that name
/// in the Agent group: a Group there by that name that no other pairing holds, such as one the
/// user renamed for it, or else a new one. Its token, scope and rights stay; a Standing approval
/// it had on the Group it leaves is removed.
#[tauri::command]
#[specta::specta]
pub async fn give_pairing_new_subgroup(
    core: Core<'_>,
    vault: VaultId,
    pairing: String,
    name: String,
) -> ApiResult<AgentPairingView> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    let given = core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = self::pairing(&settings, &pairing)?;
        workspace
            .give_new_subgroup(vault, pairing.id(), &name)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(AgentPairingView::of(&given))
}

/// What an Agent access decision is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentUseKind {
    /// A program `keefast-agent run` starts, by its executable's name.
    Program,
    /// A host an `http_request` goes to.
    Host,
}

impl AgentUseKind {
    fn agent_use(self, name: String) -> AgentUse {
        match self {
            Self::Program => AgentUse::Program(name),
            Self::Host => AgentUse::Host(name),
        }
    }
}

/// A remembered Agent access decision: an Agent pairing using an Entry with a program, or at
/// a host.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentDecisionView {
    pub pairing: String,
    pub pairing_name: String,
    pub kind: AgentUseKind,
    /// The program's executable name, such as `gh`, or the host, such as `api.github.com`.
    pub name: String,
    pub allow: bool,
    /// Whether the program is a shell or interpreter, which keefast never remembers a decision
    /// for. Such a decision was remembered before keefast knew the program as one: an allow no
    /// longer applies, as every use asks, and a deny still holds.
    pub never_remembered: bool,
}

/// What the Entry editor's Agents section shows for an Entry.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryAgentAccess {
    /// The Agent pairings that can use the Entry, from their own subgroup or a Group of their
    /// Pairing scope. Empty when no pairing's scope reaches it.
    pub pairings: Vec<AgentPairingView>,
    /// Its remembered decisions, by pairing name, then programs before hosts, then name.
    pub decisions: Vec<AgentDecisionView>,
    /// The hosts `http_request` may send its secrets to, as kept: host names, IP addresses, or
    /// `*.` and a domain for its subdomains.
    pub allowed_hosts: Vec<String>,
    /// Whether it is marked "Agents may reveal": `reveal_secret` may hand its values to a
    /// model, when the user allows it at the prompt, every time.
    pub agents_may_reveal: bool,
    /// Whether it is marked Always ask: every use by any pairing asks the user, whatever its
    /// Agent access decisions, a Standing approval or the Default agent policy say, and the
    /// answer is never remembered.
    pub always_ask: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn get_entry_agent_access(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
) -> ApiResult<EntryAgentAccess> {
    let entry = entry.resolve()?;
    core.read(|workspace| {
        let id = vault.resolve_open(workspace)?;
        let open = workspace
            .readable_vault(id)
            .ok_or_else(ApiError::vault_not_found)?
            .vault();
        Ok(entry_access(open, entry))
    })
}

/// What the Entry editor's Agents section shows for `entry`.
fn entry_access(vault: &Vault, entry: keefast_core::EntryId) -> EntryAgentAccess {
    let settings = AgentSettings::of(vault);
    let mut decisions: Vec<AgentDecisionView> = settings
        .decisions_on(entry)
        .filter_map(|decision| {
            let (kind, name, never_remembered) = match &decision.agent_use {
                AgentUse::Program(program) => (
                    AgentUseKind::Program,
                    program,
                    keefast_agent::programs::is_shell_or_interpreter(program),
                ),
                AgentUse::Host(host) => (AgentUseKind::Host, host, false),
            };
            // A revoked pairing's decisions no longer matter.
            let pairing = settings.pairing(&decision.pairing)?;
            Some(AgentDecisionView {
                pairing: pairing.id().as_str().to_owned(),
                pairing_name: pairing.name().to_owned(),
                kind,
                name: name.clone(),
                allow: decision.decision == AgentDecision::Allow,
                never_remembered,
            })
        })
        .collect();
    decisions.sort_by(|a, b| {
        (a.pairing_name.as_str(), a.kind, a.name.as_str()).cmp(&(
            b.pairing_name.as_str(),
            b.kind,
            b.name.as_str(),
        ))
    });
    EntryAgentAccess {
        pairings: pairings_reading(vault, entry)
            .iter()
            .map(AgentPairingView::of)
            .collect(),
        decisions,
        allowed_hosts: settings.allowed_hosts(entry).to_vec(),
        agents_may_reveal: settings.agents_may_reveal(entry),
        always_ask: settings.always_ask(entry),
    }
}

/// Remembers that the Agent pairing `pairing` may (`allow`) or may not use the Entry with a
/// program, by its executable's name, or at a host. Shells and interpreters are refused: they
/// ask every time.
#[tauri::command]
#[specta::specta]
pub async fn remember_agent_decision(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    pairing: String,
    kind: AgentUseKind,
    name: String,
    allow: bool,
) -> ApiResult<()> {
    let entry = entry.resolve()?;
    let name = match kind {
        AgentUseKind::Program => {
            let program = keefast_agent::programs::program_name(name.trim());
            if program.is_empty() {
                return Err(ApiError::invalid("Name the program, such as gh."));
            }
            program
        }
        AgentUseKind::Host => match keefast_agent::hosts::normalize_allowed_host(&name) {
            // A decision is for one host a request goes to, never a wildcard.
            Some(host) if !host.starts_with("*.") => host,
            _ => return Err(ApiError::invalid("Name the host, such as api.github.com.")),
        },
    };
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = self::pairing(&settings, &pairing)?;
        let decision = if allow {
            AgentDecision::Allow
        } else {
            AgentDecision::Deny
        };
        workspace
            .remember_agent_decision(vault, entry, pairing.id(), &kind.agent_use(name), decision)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Forgets a remembered decision, so the use follows the Default agent policy again.
#[tauri::command]
#[specta::specta]
pub async fn forget_agent_decision(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    pairing: String,
    kind: AgentUseKind,
    name: String,
) -> ApiResult<()> {
    let entry = entry.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        let settings = workspace
            .agent_settings(vault)
            .ok_or_else(ApiError::vault_not_found)?;
        let pairing = self::pairing(&settings, &pairing)?;
        workspace
            .forget_agent_decision(vault, entry, pairing.id(), &kind.agent_use(name))
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Sets the hosts `http_request` may send the Entry's secrets to, and returns them as kept:
/// lower case, without schemes or paths, without repeats. Refused whole if one isn't a host.
#[tauri::command]
#[specta::specta]
pub async fn set_entry_allowed_hosts(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    hosts: Vec<String>,
) -> ApiResult<Vec<String>> {
    let entry = entry.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    let kept = core.update(|workspace| {
        workspace
            .set_agent_allowed_hosts(vault, entry, &hosts)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(kept)
}

/// Marks the Entry "Agents may reveal", or takes the mark off. Each reveal still asks.
#[tauri::command]
#[specta::specta]
pub async fn set_entry_agents_may_reveal(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    may_reveal: bool,
) -> ApiResult<()> {
    let entry = entry.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        workspace
            .set_agents_may_reveal(vault, entry, may_reveal)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Marks the Entry Always ask, or takes the mark off. While it is on, every use by any pairing
/// asks, and its Agent access decisions are kept but don't answer.
#[tauri::command]
#[specta::specta]
pub async fn set_entry_always_ask(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    always_ask: bool,
) -> ApiResult<()> {
    let entry = entry.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        workspace
            .set_always_ask(vault, entry, always_ask)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// What Agents on this computer did with the Vault's secrets, newest first: the Vault's own
/// audit log, which this desktop keeps as its in-app host (ADR 0012 "Audit").
#[tauri::command]
#[specta::specta]
pub async fn get_vault_agent_activity(
    core: Core<'_>,
    vault: VaultId,
) -> ApiResult<Vec<super::agent_hosts::AgentActivityRecord>> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    let core = std::sync::Arc::clone(&core);
    let records = super::blocking(move || {
        crate::in_app_agents::activity(&core, vault, keefast_agent::approver::ACTIVITY_LINES)
    })
    .await??;
    Ok(records.into_iter().rev().map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keefast_agent::{AgentCredential, AgentSettingsExt, NewAgentPairing, PairingKind};
    use keefast_workspace::{LocalStorage, UnlockSecrets, VaultLocation, Workspace};

    use super::{AgentPolicy, entry_access, view};

    /// A Vault whose Agent group `Agents` has the subgroup `shared`, with the Agent pairing
    /// `claude` and the Gateway pairing `agentes`, which reads `shared` and writes.
    fn vault_with_a_gateway() -> (Workspace, keefast_workspace::VaultId, tempfile::TempDir) {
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
        let shared = workspace.create_group(vault, agents, "shared").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        workspace
            .create_agent_pairing(vault, "claude", vec![], false)
            .unwrap();
        workspace
            .create_gateway_pairing(vault, "agentes", vec![shared], true)
            .unwrap();
        (workspace, vault, dir)
    }

    #[test]
    fn gateway_pairings_are_listed_apart_with_what_they_read_and_whether_they_write() {
        let (workspace, vault, _dir) = vault_with_a_gateway();

        let shown = view(workspace.readable_vault(vault).unwrap().vault());

        let agents: Vec<&str> = shown.pairings.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(agents, ["claude"]);
        let [gateway] = shown.gateways.as_slice() else {
            panic!("expected one Gateway pairing, got {:?}", shown.gateways);
        };
        assert_eq!(gateway.name, "agentes");
        let id_of = |path: &str| {
            shown
                .groups
                .iter()
                .find(|group| group.path == path)
                .map(|group| group.id.clone())
                .unwrap()
        };
        assert_eq!(gateway.group, id_of("Agents/agentes"));
        assert_eq!(gateway.scope, [id_of("Agents/shared")]);
        assert!(gateway.can_create);
        assert!(!gateway.may_write_in_scope);
    }

    #[test]
    fn pairing_as_a_live_pairings_renamed_subgroup_tells_the_user_which_pairing_holds_it() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let settings = workspace.agent_settings(vault).unwrap();
        let claude = settings.pairings().iter().find(|p| p.name() == "claude");
        workspace
            .rename_group(vault, claude.unwrap().group(), "twin")
            .unwrap();

        let refused = workspace
            .create_agent_pairing(vault, "twin", vec![], false)
            .unwrap_err();
        let shown = crate::error::ApiError::from(refused);

        assert_eq!(shown.kind, crate::error::ErrorKind::Invalid);
        assert_eq!(
            shown.message,
            "The Group “Agents/twin” is the own subgroup of the pairing “claude”: give this \
             pairing another name, or rename that Group first."
        );
    }

    #[test]
    fn a_pairing_an_earlier_one_holds_the_subgroup_of_is_shown_as_needing_a_new_one() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let settings = workspace.agent_settings(vault).unwrap();
        let claude = settings.pairings().iter().find(|p| p.name() == "claude");
        let group = claude.unwrap().group();
        // As a Merge leaves two copies that each paired into one free Group.
        workspace
            .add_agent_pairing(
                vault,
                NewAgentPairing {
                    name: "twin".to_owned(),
                    group,
                    scope: vec![],
                    can_create: true,
                    credential: AgentCredential::token("kfa_twin"),
                    kind: PairingKind::Agent,
                },
            )
            .unwrap();

        let shown = view(workspace.readable_vault(vault).unwrap().vault());

        // Made within one second by this clock, the lower id is the earlier: exactly one of
        // the two needs a new subgroup, naming the other.
        let flagged: Vec<_> = shown
            .pairings
            .iter()
            .filter_map(|p| Some((p.name.as_str(), p.needs_new_subgroup.as_ref()?)))
            .collect();
        let [(later, needs)] = flagged.as_slice() else {
            panic!("expected one pairing flagged, got {flagged:?}");
        };
        let earlier = if *later == "twin" { "claude" } else { "twin" };
        assert_eq!(needs.earlier, earlier);
        assert!(needs.same_subgroup);
        assert!(shown.gateways[0].needs_new_subgroup.is_none());
    }

    #[test]
    fn a_pairings_may_write_in_its_scope_switch_is_shown_on_its_row() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let settings = workspace.agent_settings(vault).unwrap();
        let gateway = settings.pairings().iter().find(|p| p.name() == "agentes");
        let gateway = gateway.unwrap().id().clone();
        workspace
            .set_may_write_in_scope(vault, &gateway, true)
            .unwrap();

        let shown = view(workspace.readable_vault(vault).unwrap().vault());

        assert!(shown.gateways[0].may_write_in_scope);
        assert!(!shown.pairings[0].may_write_in_scope);
    }

    #[test]
    fn the_groups_marked_hidden_from_agents_are_listed_and_a_cleared_one_is_not() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let root = workspace.vault(vault).unwrap().vault().root().id();
        let private = workspace.create_group(vault, root, "Private").unwrap();
        let mail = workspace.create_group(vault, private, "Mail").unwrap();
        workspace
            .set_group_hidden_from_agents(vault, private, true)
            .unwrap();
        workspace
            .set_group_hidden_from_agents(vault, mail, true)
            .unwrap();
        workspace
            .set_group_hidden_from_agents(vault, mail, false)
            .unwrap();

        let shown = view(workspace.readable_vault(vault).unwrap().vault());

        let private: crate::dto::GroupId = private.into();
        assert_eq!(shown.hidden_groups, [private]);
    }

    #[test]
    fn a_decision_for_a_program_keefast_never_remembers_is_marked() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let open = workspace.readable_vault(vault).unwrap().vault();
        let entry = open.root().all_entries().next().unwrap().id();
        let settings = keefast_agent::AgentSettings::of(open);
        let claude = settings
            .pairings()
            .iter()
            .find(|pairing| pairing.name() == "claude")
            .unwrap()
            .id()
            .clone();
        // As a keefast that didn't yet know `cargo` and `just` as shells or interpreters
        // remembered them; it refuses to remember them now.
        let remembered = |agent_use: &str, decision: &str| {
            (
                format!(
                    "keefast_AGENT_DECISION_{}_{}_{agent_use}",
                    entry.to_hex(),
                    claude.as_str()
                ),
                decision.to_owned(),
            )
        };
        workspace
            .set_vault_custom_data(
                vault,
                &[
                    remembered("program:cargo", "allow"),
                    remembered("program:just", "deny"),
                    remembered("program:gh", "allow"),
                    remembered("host:api.github.com", "allow"),
                ],
            )
            .unwrap();

        let shown = entry_access(workspace.readable_vault(vault).unwrap().vault(), entry);

        let marked: Vec<(&str, bool, bool)> = shown
            .decisions
            .iter()
            .map(|decision| {
                (
                    decision.name.as_str(),
                    decision.allow,
                    decision.never_remembered,
                )
            })
            .collect();
        assert_eq!(
            marked,
            [
                ("cargo", true, true),
                ("gh", true, false),
                ("just", false, true),
                ("api.github.com", true, false),
            ]
        );
    }

    #[test]
    fn the_groups_a_scope_can_hold_are_every_group_but_the_recycle_bin_from_the_root() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let root = workspace.vault(vault).unwrap().vault().root().id();
        let old = workspace.create_group(vault, root, "Old").unwrap();
        workspace.delete_group(vault, old).unwrap();

        let shown = view(workspace.readable_vault(vault).unwrap().vault());

        let root_group = &shown.groups[0];
        assert_eq!((root_group.path.as_str(), root_group.depth), ("", 0));
        let shared = shown
            .groups
            .iter()
            .find(|group| group.path == "Agents/shared")
            .unwrap();
        assert_eq!((shared.name.as_str(), shared.depth), ("shared", 2));
        let bin: crate::dto::GroupId = workspace
            .vault(vault)
            .unwrap()
            .vault()
            .recycle_bin()
            .unwrap()
            .into();
        assert!(
            shown
                .groups
                .iter()
                .all(|group| group.id != bin && group.name != "Old"),
            "{:?}",
            shown.groups
        );
    }

    #[test]
    fn the_default_agent_policy_set_is_the_one_stored_and_shown() {
        let (mut workspace, vault, _dir) = vault_with_a_gateway();
        let shown = |workspace: &Workspace| {
            view(workspace.readable_vault(vault).unwrap().vault()).default_agent_policy
        };
        assert_eq!(shown(&workspace), AgentPolicy::Ask);

        for (policy, stored) in [
            (
                AgentPolicy::AlwaysDeny,
                keefast_agent::DefaultAgentPolicy::Deny,
            ),
            (AgentPolicy::Ask, keefast_agent::DefaultAgentPolicy::Ask),
        ] {
            workspace
                .set_default_agent_policy(vault, policy.into())
                .unwrap();

            let settings = workspace.agent_settings(vault).unwrap();
            assert_eq!(settings.default_agent_policy(), stored);
            assert_eq!(shown(&workspace), policy);
        }
    }
}

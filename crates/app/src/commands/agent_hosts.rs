//! Settings → Agent hosts, and the approval prompt (ADR 0012 "Approvals"): the Headless hosts
//! this desktop keefast is an Approver for, and its answers to their prompts. A host's token is
//! given once, when it is added, and kept in the OS secret store; no command returns it.

use serde::Serialize;
use specta::Type;

use super::agents::{AgentPairingKind, ScopeGroup};
use super::{Core, blocking};
use crate::agent_hosts::{
    self, Connection, HostView, WaitingConsent, WaitingPairingRequest, WaitingPrompt,
};
use crate::dto::GroupId;
use crate::error::ApiResult;

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_agent_hosts,
            add_agent_host,
            remove_agent_host,
            answer_agent_prompt,
            answer_agent_consent,
            answer_agent_pairing_request,
            get_agent_activity,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// How an Agent host's prompt stream stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentHostState {
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentHostView {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Whether it is trusted by a certificate the user gave rather than the public roots.
    pub trusts_own_certificate: bool,
    pub state: AgentHostState,
    /// Why it is disconnected; keefast connects again by itself.
    pub problem: Option<String>,
}

impl From<HostView> for AgentHostView {
    fn from(host: HostView) -> Self {
        let (state, problem) = match host.connection {
            Connection::Connecting => (AgentHostState::Connecting, None),
            Connection::Connected => (AgentHostState::Connected, None),
            Connection::Disconnected(why) => (AgentHostState::Disconnected, Some(why)),
        };
        Self {
            id: host.id,
            name: host.name,
            url: host.url,
            trusts_own_certificate: host.trusts_own_certificate,
            state,
            problem,
        }
    }
}

/// An Agent's use of a secret that a Headless host asks this Approver about: the oldest one
/// waiting.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingAgentPrompt {
    pub id: String,
    /// The Agent host asking, by its id and the name the user gave it.
    pub host: String,
    pub host_name: String,
    /// The Agent pairing whose Agent asks.
    pub pairing: String,
    pub entry_title: String,
    /// The Secret reference the Agent named the Entry by.
    pub reference: String,
    /// The program a remembered answer is remembered for.
    pub program: String,
    /// The program and its arguments, whole.
    pub command: Vec<String>,
    /// Whether the answer may be remembered: never for shells and interpreters.
    pub can_remember: bool,
    /// For an `http_request`, the host it goes to; `command` is then its method and URL, with
    /// placeholders where the secrets go.
    pub http_host: Option<String>,
    /// For a `reveal_secret`: allowing it hands the value to the Agent, and so to the model
    /// behind it. It can never be remembered.
    pub reveal: bool,
    /// The Entry is marked Always ask: that is why it asks, and why the answer can never be
    /// remembered, whatever the program.
    pub always_ask: bool,
    /// For a write, what it writes: allowing it changes the Vault. `entryTitle` is then the
    /// Entry changed, or the title of the one created, and it can never be remembered.
    pub write: Option<PendingWrite>,
    /// For a Gateway pairing's resolve: allowing it hands the value to the gateway, such as
    /// agentes-chat, which keeps it from its models. `pairing` is then the Gateway pairing's,
    /// and it names no program.
    pub resolve: bool,
    /// For a resolve, whom the gateway says it is for: its claim, which keefast can't verify.
    pub claimed_for: Option<AgentActivityClaim>,
    /// When the host denies it unanswered, in seconds since 1970 UTC.
    pub expires: u32,
    /// How many prompts wait besides this one.
    pub more: u32,
}

impl PendingAgentPrompt {
    pub fn of(waiting: &WaitingPrompt, more: usize) -> Self {
        let prompt = &waiting.prompt;
        Self {
            id: waiting.id.clone(),
            host: waiting.host.clone(),
            host_name: waiting.host_name.clone(),
            pairing: prompt.pairing.clone(),
            entry_title: prompt.entry_title.clone(),
            reference: prompt.reference.clone(),
            program: prompt.program.clone(),
            command: prompt.command.clone(),
            can_remember: prompt.can_remember,
            http_host: prompt.host.clone(),
            reveal: prompt.reveal,
            always_ask: prompt.always_ask,
            write: prompt.write.as_ref().map(|write| PendingWrite {
                action: write.action.as_str().to_owned(),
                fields: write.fields.clone(),
                new_in: write.new_in.clone(),
                drops_versions: write.drops_history.versions,
                loses_replaced: write.drops_history.replaced,
            }),
            resolve: prompt.resolve,
            claimed_for: prompt.claimed_for.clone().map(AgentActivityClaim::from),
            expires: unix_seconds(waiting.expires),
            more: u32::try_from(more).unwrap_or(u32::MAX),
        }
    }
}

/// What a write an Approver is asked about writes, never with a value.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingWrite {
    /// `store`, `create`, `create_login` or `update_login`, as the Activity names it.
    pub action: String,
    /// The names of the fields it sets.
    pub fields: Vec<String>,
    /// For a write that creates an Entry, the path of the Group it goes in, `/` for the root
    /// Group.
    pub new_in: Option<String>,
    /// For a change, how many of the versions already in the Entry's history, oldest first,
    /// keeping the one it replaces pushes out.
    pub drops_versions: u32,
    /// For a change, whether the version it replaces is dropped too, the moment it is kept, so
    /// nothing in the history undoes it.
    pub loses_replaced: bool,
}

/// An MCP client pairing with a Headless host by OAuth, which this Approver may let in by
/// typing the code its consent page shows: the oldest one waiting, once no prompt does.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingAgentConsent {
    pub id: String,
    /// The Agent host asking, by its id and the name the user gave it.
    pub host: String,
    pub host_name: String,
    /// The name the client registered with: its own claim.
    pub client: String,
    /// Where the browser goes back to once approved, by its host.
    pub redirect: String,
    /// The Agent group's subgroups the new pairing may also read.
    pub subgroups: Vec<String>,
    /// The Agent pairing the client has already, which approving lets in again.
    pub paired_as: Option<String>,
    /// When the host forgets it, in seconds since 1970 UTC.
    pub expires: u32,
    /// How many consents wait besides this one.
    pub more: u32,
}

impl PendingAgentConsent {
    pub fn of(waiting: &WaitingConsent, more: usize) -> Self {
        let consent = &waiting.consent;
        Self {
            id: waiting.id.clone(),
            host: waiting.host.clone(),
            host_name: waiting.host_name.clone(),
            client: consent.client.clone(),
            redirect: consent.redirect.clone(),
            subgroups: consent.subgroups.clone(),
            paired_as: consent.paired_as.clone(),
            expires: unix_seconds(waiting.expires),
            more: u32::try_from(more).unwrap_or(u32::MAX),
        }
    }
}

/// A tool on another machine asking a Headless host for an Agent pairing (`keefast-agent
/// connect`), which this Approver approves with the code the requester printed: the oldest one
/// waiting, once no prompt does. The tool, the name and the address are what the
/// requester and the host say, unverified.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingAgentPairingRequest {
    pub id: String,
    /// The Agent host asking, by its id and the name the user gave it.
    pub host: String,
    pub host_name: String,
    /// The tool, by its id and its name: the requester's claim.
    pub tool: String,
    pub tool_name: String,
    /// The name the requester asked for: its claim, which the user may change.
    pub name: String,
    /// The address the request came from, as the host saw it.
    pub source: Option<String>,
    /// The Groups of the host's Vault a Pairing scope can hold, in tree order from the root
    /// Group.
    pub groups: Vec<ScopeGroup>,
    /// The host's Agent group, if its Vault has one.
    pub agent_group: Option<GroupId>,
    /// The Groups of the host's Vault marked Hidden from Agents: no pairing reaches them or the
    /// Groups below them, so the scope picker offers none of them.
    pub hidden_groups: Vec<GroupId>,
    /// When the host forgets it, in seconds since 1970 UTC.
    pub expires: u32,
    /// How many pairing requests wait besides this one.
    pub more: u32,
    /// Whether this desktop asked for it, connecting a tool on this computer: approving it sends
    /// the code this desktop was given, with nothing to type. Any other came from another
    /// machine, or from someone else: approving it takes the code `keefast-agent connect`
    /// printed, typed, which no Approver is ever told.
    pub started_here: bool,
}

impl PendingAgentPairingRequest {
    pub fn of(waiting: &WaitingPairingRequest, more: usize, started_here: bool) -> Self {
        let request = &waiting.request;
        Self {
            id: waiting.id.clone(),
            host: waiting.host.clone(),
            host_name: waiting.host_name.clone(),
            tool: request.tool.clone(),
            tool_name: request.tool_name.clone(),
            name: request.name.clone(),
            source: request.source.clone(),
            groups: request
                .groups
                .iter()
                .map(|group| ScopeGroup {
                    id: GroupId(group.id.clone()),
                    name: group.name.clone(),
                    path: group.path.clone(),
                    depth: group.depth,
                })
                .collect(),
            agent_group: request.agent_group.clone().map(GroupId),
            hidden_groups: request.hidden_groups.iter().cloned().map(GroupId).collect(),
            expires: unix_seconds(waiting.expires),
            more: u32::try_from(more).unwrap_or(u32::MAX),
            started_here,
        }
    }
}

/// Seconds since 1970 UTC, as a `u32` (good until 2106): the UI's bindings refuse 64-bit
/// numbers, and an `f64` would come out as `number | null`.
fn unix_seconds(time: std::time::SystemTime) -> u32 {
    time.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u32::try_from(since.as_secs()).unwrap_or(u32::MAX)
        })
}

#[tauri::command]
#[specta::specta]
pub async fn get_agent_hosts(core: Core<'_>) -> ApiResult<Vec<AgentHostView>> {
    Ok(core
        .agent_hosts()
        .views()
        .into_iter()
        .map(Into::into)
        .collect())
}

/// Becomes an Approver for the Agent host at `url`, with the token `keefast-agent pairing
/// approver` printed there. An empty name names it by its address.
#[tauri::command]
#[specta::specta]
pub async fn add_agent_host(
    core: Core<'_>,
    name: String,
    url: String,
    token: String,
    certificate: Option<String>,
) -> ApiResult<AgentHostView> {
    agent_hosts::add(&core, &name, &url, &token, certificate.as_deref()).map(Into::into)
}

#[tauri::command]
#[specta::specta]
pub async fn remove_agent_host(core: Core<'_>, host: String) -> ApiResult<()> {
    agent_hosts::remove(&core, &host)
}

/// Answers the prompt `id` from `host`: allow or deny, and with `remember`, as an Agent access
/// decision saved in the Vault.
#[tauri::command]
#[specta::specta]
pub async fn answer_agent_prompt(
    core: Core<'_>,
    host: String,
    id: String,
    allow: bool,
    remember: bool,
) -> ApiResult<()> {
    let core = std::sync::Arc::clone(&core);
    blocking(move || agent_hosts::answer(&core, &host, &id, allow, remember)).await?
}

/// Answers the OAuth consent `id` from `host`. Approving needs the `code` its consent page
/// shows, and makes the Agent pairing `name` (or as the client calls itself, if empty), reading
/// the subgroups `reads` too and creating Entries if `can_create`. Denying sends the client
/// away.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn answer_agent_consent(
    core: Core<'_>,
    host: String,
    id: String,
    approve: bool,
    code: String,
    name: String,
    reads: Vec<String>,
    can_create: bool,
) -> ApiResult<()> {
    let core = std::sync::Arc::clone(&core);
    let answer = keefast_agent::ConsentAnswer {
        approve,
        code,
        name,
        reads,
        can_create,
    };
    blocking(move || agent_hosts::answer_agent_consent(&core, &host, &id, &answer)).await?
}

/// Answers the pairing request `id` from `host`, with the three Connect questions: the Groups
/// of its Pairing scope besides its own subgroup (none for that alone, the root Group for the
/// Whole Vault), and whether it works `unattended`, with Standing approvals that also cover
/// shells and interpreters if `shells`. It is called `name`, or as it asked if empty. Approving
/// takes the `code` `keefast-agent connect` printed, as typed, unless this desktop started the
/// request: then it sends its own. Denying takes no code, and tells the requester so.
#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn answer_agent_pairing_request(
    core: Core<'_>,
    host: String,
    id: String,
    approve: bool,
    code: String,
    name: String,
    scope: Vec<GroupId>,
    unattended: bool,
    shells: bool,
) -> ApiResult<()> {
    let core = std::sync::Arc::clone(&core);
    let answer = keefast_agent::pairing_request::PairingRequestAnswer {
        approve,
        code,
        name,
        scope: scope.into_iter().map(|group| group.0).collect(),
        unattended,
        shells: unattended && shells,
    };
    blocking(move || agent_hosts::answer_agent_pairing_request(&core, &host, &id, &answer)).await?
}

/// What an Agent did, or asked to do, as a Headless host's audit log names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivityAction {
    List,
    Use,
    HttpRequest,
    Create,
    Store,
    Reveal,
    /// A Gateway pairing resolving an Entry's value, with no prompt.
    Resolve,
    /// A Gateway pairing creating a login in its own subgroup.
    CreateLogin,
    /// A Gateway pairing changing a login's username or password in its own subgroup.
    UpdateLogin,
    /// An Approver's answer to a tool's pairing request (`keefast-agent connect`), or, with no
    /// tool and no Approver, how many were refused at once or left unanswered since the last
    /// such record.
    PairingRequest,
    /// The Agent pairing made for an approved request, once its requester confirmed it holds
    /// the token.
    Pair,
    /// One a later host logs and this keefast doesn't know.
    Other,
}

impl From<keefast_agent::AuditAction> for AgentActivityAction {
    fn from(action: keefast_agent::AuditAction) -> Self {
        use keefast_agent::AuditAction;
        match action {
            AuditAction::List => Self::List,
            AuditAction::Use => Self::Use,
            AuditAction::HttpRequest => Self::HttpRequest,
            AuditAction::Create => Self::Create,
            AuditAction::Store => Self::Store,
            AuditAction::Reveal => Self::Reveal,
            AuditAction::Resolve => Self::Resolve,
            AuditAction::CreateLogin => Self::CreateLogin,
            AuditAction::UpdateLogin => Self::UpdateLogin,
            AuditAction::PairingRequest => Self::PairingRequest,
            AuditAction::Pair => Self::Pair,
            AuditAction::Other => Self::Other,
        }
    }
}

/// Whether an Agent's request went through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentActivityOutcome {
    Allowed,
    Denied,
}

/// The rule that allowed or denied a use (ADR 0016 "One order decides"), as the Activity view
/// names it beside the outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AgentActivityRule {
    /// The Entry is marked Always ask: the user's answer at a prompt that never remembers it, or
    /// the lack of one, which the record's reason says.
    AlwaysAsk,
    /// An Agent access decision remembered for the Entry and the program or host.
    AgentAccessDecision,
    /// A Standing approval on the Entry's Group or one above it: for a Gateway pairing, the one
    /// each of its Groups carries.
    StandingApproval,
    /// The Default agent policy.
    DefaultAgentPolicy,
    /// The user's answer at a prompt, or the lack of one.
    Prompt,
    /// One a later host logs and this keefast doesn't know.
    Other,
}

impl From<keefast_agent::DecidingRule> for AgentActivityRule {
    fn from(rule: keefast_agent::DecidingRule) -> Self {
        use keefast_agent::DecidingRule;
        match rule {
            DecidingRule::AlwaysAsk => Self::AlwaysAsk,
            DecidingRule::AgentAccessDecision => Self::AgentAccessDecision,
            DecidingRule::StandingApproval => Self::StandingApproval,
            DecidingRule::DefaultAgentPolicy => Self::DefaultAgentPolicy,
            DecidingRule::Prompt => Self::Prompt,
            DecidingRule::Other => Self::Other,
        }
    }
}

/// Whom a Gateway said a call was for: its claim, which keefast can't verify, so the Activity
/// view marks it unverified.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentActivityClaim {
    pub agent: Option<String>,
    pub person: Option<String>,
    pub run: Option<String>,
}

impl From<keefast_agent::ClaimedFor> for AgentActivityClaim {
    fn from(claim: keefast_agent::ClaimedFor) -> Self {
        Self {
            agent: claim.agent,
            person: claim.person,
            run: claim.run,
        }
    }
}

/// One record of a Headless host's audit log: something an Agent or a Gateway did, or was
/// refused. It never holds a value.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentActivityRecord {
    /// When, in seconds since 1970 UTC.
    pub time: u32,
    /// The pairing's name, as it was then.
    pub pairing: String,
    /// Whether that pairing is an Agent's or a Gateway's.
    pub kind: AgentPairingKind,
    pub action: AgentActivityAction,
    pub entry_uuid: Option<String>,
    pub entry_title: Option<String>,
    /// The program a `use` was for.
    pub program: Option<String>,
    /// An `http_request`'s method and host.
    pub method: Option<String>,
    pub http_host: Option<String>,
    /// The field a `store` set or a `reveal` showed, by name.
    pub field: Option<String>,
    pub outcome: AgentActivityOutcome,
    /// What decided it, such as "allowed once at a prompt", when the host says.
    pub reason: Option<String>,
    /// The rule that decided a use, when the host names one: none for a list or a write.
    pub decided_by: Option<AgentActivityRule>,
    /// Whom a Gateway said it was for, unverified.
    pub claimed_for: Option<AgentActivityClaim>,
    /// The tool a pairing request named: the requester's claim, unverified.
    pub tool: Option<String>,
    /// The address a pairing request came from, as the host saw it.
    pub source: Option<String>,
    /// The Approver that answered a pairing request.
    pub approver: Option<String>,
}

impl From<keefast_agent::AuditRecord> for AgentActivityRecord {
    fn from(record: keefast_agent::AuditRecord) -> Self {
        // A write that found no Entry names what it named, with no UUID.
        let (entry_uuid, entry_title) = match record.entry {
            Some(entry) => (
                Some(entry.uuid).filter(|uuid| !uuid.is_empty()),
                Some(entry.title),
            ),
            None => (None, None),
        };
        Self {
            time: u32::try_from(record.time).unwrap_or(u32::MAX),
            pairing: record.pairing,
            kind: record.kind.into(),
            action: record.action.into(),
            entry_uuid,
            entry_title,
            program: record.program,
            method: record.method,
            http_host: record.host,
            field: record.field,
            outcome: match record.outcome {
                keefast_agent::AuditOutcome::Allowed => AgentActivityOutcome::Allowed,
                keefast_agent::AuditOutcome::Denied => AgentActivityOutcome::Denied,
            },
            reason: record.reason,
            decided_by: record.decided_by.map(Into::into),
            claimed_for: record.claimed_for.map(Into::into),
            tool: record.tool,
            source: record.source,
            approver: record.approver,
        }
    }
}

/// The Activity of the Agent host `host`: its audit log's latest records, newest first.
#[tauri::command]
#[specta::specta]
pub async fn get_agent_activity(
    core: Core<'_>,
    host: String,
) -> ApiResult<Vec<AgentActivityRecord>> {
    let core = std::sync::Arc::clone(&core);
    let records = blocking(move || {
        agent_hosts::activity(&core, &host, keefast_agent::approver::ACTIVITY_LINES)
    })
    .await??;
    Ok(records.into_iter().rev().map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use keefast_agent::{
        AuditAction, AuditEntry, AuditOutcome, AuditRecord, ClaimedFor, DecidingRule, PairingKind,
    };

    use super::{AgentActivityAction, AgentActivityRecord, AgentActivityRule, AgentPairingKind};

    fn gateway_record(action: AuditAction) -> AuditRecord {
        AuditRecord {
            time: 1_900_000_000,
            pairing: "agentes".to_owned(),
            pairing_id: "0123456789abcdef".to_owned(),
            kind: PairingKind::Gateway,
            action,
            entry: Some(AuditEntry {
                uuid: "00".repeat(16),
                title: "GitHub".to_owned(),
            }),
            program: None,
            method: None,
            host: None,
            field: None,
            outcome: AuditOutcome::Allowed,
            reason: None,
            decided_by: None,
            claimed_for: Some(ClaimedFor {
                agent: Some("researcher".to_owned()),
                person: Some("ana".to_owned()),
                run: None,
            }),
            tool: None,
            source: None,
            approver: None,
        }
    }

    #[test]
    fn a_gateways_resolves_and_writes_show_as_themselves_with_the_claim_it_made() {
        let actions = [
            AuditAction::Resolve,
            AuditAction::CreateLogin,
            AuditAction::UpdateLogin,
        ]
        .map(|action| AgentActivityRecord::from(gateway_record(action)).action);

        assert_eq!(
            actions,
            [
                AgentActivityAction::Resolve,
                AgentActivityAction::CreateLogin,
                AgentActivityAction::UpdateLogin,
            ]
        );
        let shown = AgentActivityRecord::from(gateway_record(AuditAction::Resolve));
        assert_eq!(shown.kind, AgentPairingKind::Gateway);
        let claim = shown.claimed_for.unwrap();
        assert_eq!(claim.agent.as_deref(), Some("researcher"));
        assert_eq!(claim.person.as_deref(), Some("ana"));
        assert_eq!(claim.run, None);
    }

    #[test]
    fn an_agents_record_shows_its_kind_and_no_claim() {
        let mut record = gateway_record(AuditAction::Use);
        record.kind = PairingKind::Agent;
        record.claimed_for = None;

        let shown = AgentActivityRecord::from(record);

        assert_eq!(shown.kind, AgentPairingKind::Agent);
        assert!(shown.claimed_for.is_none());
    }

    #[test]
    fn a_use_shows_the_rule_that_decided_it() {
        let mut record = gateway_record(AuditAction::Use);
        record.kind = PairingKind::Agent;
        record.decided_by = Some(DecidingRule::StandingApproval);

        let shown = AgentActivityRecord::from(record);
        let listed = AgentActivityRecord::from(gateway_record(AuditAction::List));

        assert_eq!(shown.decided_by, Some(AgentActivityRule::StandingApproval));
        assert_eq!(listed.decided_by, None);
    }

    #[test]
    fn a_use_of_an_entry_marked_always_ask_shows_always_ask_as_its_rule() {
        let mut record = gateway_record(AuditAction::Use);
        record.kind = PairingKind::Agent;
        record.decided_by = Some(DecidingRule::AlwaysAsk);

        let shown = AgentActivityRecord::from(record);

        assert_eq!(shown.decided_by, Some(AgentActivityRule::AlwaysAsk));
    }
}

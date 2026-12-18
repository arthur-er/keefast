//! Each audit record of a use says which rule decided it (ADR 0016 "One order decides", spec
//! #213 "The audit record gains the deciding rule"): a remembered Agent access decision, the
//! user's answer at a prompt, the Default agent policy, or a Standing approval, such as the one each
//! of a Gateway pairing's Groups carries. Records
//! no rule decided, such as a list, a write or a refused host, name none, and the rule is a name,
//! never a value.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use keefast_agent::gateway::{GatewaySession, Resolve, reference};
use keefast_agent::http::HttpRequest;
use keefast_agent::{
    AgentDecision, AgentPairingId, AgentRequest, AgentSession, AgentSettingsExt, AgentUse,
    Approval, AuditAction, AuditOutcome, AuditRecord, AuditSink, CreateEntry, DecidingRule,
    DefaultAgentPolicy, StandingApproval, StandingApprovalsExt, UseSecrets,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::VaultId;
use secrecy::SecretString;
use support::{
    FakeApprover, FakeClock, FakeNetwork, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile,
};

const TOKEN: &str = "ghp_the-github-token-value";

/// A Vault whose Agent pairing `claude`, which may create Entries, has `GitHub` in its own
/// subgroup, allowed to go to api.github.com, and a Gateway pairing `agentes` with a login in its
/// own subgroup.
struct Fixture {
    shared: Arc<SharedVault>,
    vault: VaultId,
    claude: AgentPairingId,
    github: EntryId,
    agentes: AgentPairingId,
    login: EntryId,
    audit: Arc<MemoryAudit>,
    approver: Arc<FakeApprover>,
    network: Arc<FakeNetwork>,
    file: VaultFile,
}

impl Fixture {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![], true)
            .unwrap();
        let github = add(
            &mut workspace,
            vault,
            claude.pairing.group(),
            EntryFields {
                title: "GitHub".to_owned(),
                password: SecretString::from(TOKEN.to_owned()),
                ..EntryFields::default()
            },
        );
        workspace
            .set_agent_allowed_hosts(vault, github, &["api.github.com".to_owned()])
            .unwrap();
        let agentes = workspace
            .create_gateway_pairing(vault, "agentes", vec![], false)
            .unwrap();
        let login = add(
            &mut workspace,
            vault,
            agentes.pairing.group(),
            EntryFields {
                title: "github".to_owned(),
                username: "bot".to_owned(),
                password: SecretString::from(TOKEN.to_owned()),
                url: "https://github.com".to_owned(),
                ..EntryFields::default()
            },
        );
        let network = FakeNetwork::new();
        network.resolves("api.github.com", &["140.82.112.6"]);
        Self {
            shared: SharedVault::new(workspace, vault),
            vault,
            claude: claude.pairing.id().clone(),
            github,
            agentes: agentes.pairing.id().clone(),
            login,
            audit: Arc::new(MemoryAudit::default()),
            approver: FakeApprover::answering([]),
            network,
            file,
        }
    }

    fn session(&self) -> AgentSession {
        let audit: Arc<dyn AuditSink> = self.audit.clone();
        AgentSession::new(self.claude.clone(), audit)
            .with_approver(self.approver.clone())
            .with_transport(self.network.clone())
    }

    fn handle(&self, request: AgentRequest) -> Result<(), keefast_agent::AgentError> {
        self.session().handle(&*self.shared, request).map(drop)
    }

    fn run(&self, program: &str) -> Result<(), keefast_agent::AgentError> {
        self.handle(AgentRequest::UseSecrets(UseSecrets {
            references: vec!["Agents/claude/GitHub#password".to_owned()],
            command: vec![program.to_owned()],
        }))
    }

    fn http(&self, host: &str) -> Result<(), keefast_agent::AgentError> {
        self.handle(AgentRequest::Http(HttpRequest {
            method: "GET".to_owned(),
            url: format!("https://{host}/user"),
            headers: BTreeMap::from([(
                "Authorization".to_owned(),
                "Bearer {{secret:Agents/claude/GitHub#password}}".to_owned(),
            )]),
            ..HttpRequest::default()
        }))
    }

    fn set_policy(&self, policy: DefaultAgentPolicy) {
        self.shared
            .workspace()
            .set_default_agent_policy(self.vault, policy)
            .unwrap();
    }

    fn remember(&self, agent_use: AgentUse, decision: AgentDecision) {
        self.shared
            .workspace()
            .remember_agent_decision(self.vault, self.github, &self.claude, &agent_use, decision)
            .unwrap();
    }

    fn records(&self) -> Vec<AuditRecord> {
        self.audit.records()
    }

    /// The action, outcome and deciding rule of each record so far.
    fn decided(&self) -> Vec<(AuditAction, AuditOutcome, Option<DecidingRule>)> {
        self.records()
            .iter()
            .map(|record| (record.action, record.outcome, record.decided_by))
            .collect()
    }
}

fn add(
    workspace: &mut keefast_workspace::Workspace,
    vault: VaultId,
    group: GroupId,
    fields: EntryFields,
) -> EntryId {
    workspace.create_entry(vault, group, &fields).unwrap()
}

fn asking_for(field: &str) -> Resolve {
    serde_json::from_value(serde_json::json!({ "field": field })).unwrap()
}

#[test]
fn a_use_a_remembered_agent_access_decision_answers_is_logged_as_decided_by_it() {
    let fixture = Fixture::new();
    fixture.remember(AgentUse::Program("gh".to_owned()), AgentDecision::Allow);
    fixture.remember(AgentUse::Program("curl".to_owned()), AgentDecision::Deny);
    fixture.remember(
        AgentUse::Host("api.github.com".to_owned()),
        AgentDecision::Allow,
    );

    fixture.run("gh").unwrap();
    fixture.run("curl").unwrap_err();
    fixture.http("api.github.com").unwrap();

    let by_decision = Some(DecidingRule::AgentAccessDecision);
    assert_eq!(
        fixture.decided(),
        [
            (AuditAction::Use, AuditOutcome::Allowed, by_decision),
            (AuditAction::Use, AuditOutcome::Denied, by_decision),
            (AuditAction::HttpRequest, AuditOutcome::Allowed, by_decision),
        ]
    );
    assert!(fixture.approver.prompts().is_empty());
}

#[test]
fn a_use_answered_at_a_prompt_is_logged_as_decided_by_the_prompt_whatever_the_answer() {
    let fixture = Fixture::new();
    fixture.approver.answer(Approval::Allow { remember: false });
    fixture.approver.answer(Approval::Deny { remember: true });
    fixture.approver.answer(Approval::Unanswered);

    fixture.run("gh").unwrap();
    fixture.run("curl").unwrap_err();
    fixture.http("api.github.com").unwrap_err();
    // Nothing left to answer: no Approver is online.
    fixture.run("gh").unwrap_err();

    let by_prompt = Some(DecidingRule::Prompt);
    assert_eq!(
        fixture.decided(),
        [
            (AuditAction::Use, AuditOutcome::Allowed, by_prompt),
            (AuditAction::Use, AuditOutcome::Denied, by_prompt),
            (AuditAction::HttpRequest, AuditOutcome::Denied, by_prompt),
            (AuditAction::Use, AuditOutcome::Denied, by_prompt),
        ]
    );
    // The deny was remembered, so the next `curl` is decided by it, without a prompt.
    fixture.run("curl").unwrap_err();
    assert_eq!(
        fixture.records().last().unwrap().decided_by,
        Some(DecidingRule::AgentAccessDecision)
    );
}

#[test]
fn a_use_the_default_agent_policy_denies_is_logged_as_decided_by_it() {
    let fixture = Fixture::new();
    fixture.set_policy(DefaultAgentPolicy::Deny);
    fixture.run("gh").unwrap_err();
    fixture.http("api.github.com").unwrap_err();
    // A shell asks whatever was remembered, unless the policy denies everything.
    fixture.run("bash").unwrap_err();

    let by_policy = Some(DecidingRule::DefaultAgentPolicy);
    assert_eq!(
        fixture.decided(),
        [
            (AuditAction::Use, AuditOutcome::Denied, by_policy),
            (AuditAction::HttpRequest, AuditOutcome::Denied, by_policy),
            (AuditAction::Use, AuditOutcome::Denied, by_policy),
        ]
    );
    assert!(fixture.approver.prompts().is_empty());
}

#[test]
fn a_shell_a_standing_approval_doesnt_cover_is_asked_about_and_logged_as_decided_by_the_prompt() {
    let fixture = Fixture::new();
    let own = fixture
        .shared
        .workspace()
        .agent_settings(fixture.vault)
        .unwrap()
        .pairing(&fixture.claude)
        .unwrap()
        .group();
    fixture
        .shared
        .workspace()
        .set_standing_approval(
            fixture.vault,
            &fixture.claude,
            StandingApproval {
                group: own,
                ends_at: None,
                shells: false,
            },
        )
        .unwrap();
    fixture.approver.answer(Approval::Allow { remember: true });

    fixture.run("bash").unwrap();

    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Allowed,
            Some(DecidingRule::Prompt)
        )]
    );
    assert!(!fixture.approver.prompts()[0].can_remember);
}

/// Remembers `decision` for `program` on `GitHub` as a keefast that didn't yet know the program
/// as a shell or interpreter wrote it into the Vault's custom data: this one refuses to.
fn remembered_before_it_was_listed(fixture: &Fixture, program: &str, decision: &str) {
    let key = format!(
        "keefast_AGENT_DECISION_{}_{}_program:{program}",
        fixture.github.to_hex(),
        fixture.claude.as_str()
    );
    fixture
        .shared
        .workspace()
        .set_vault_custom_data(fixture.vault, &[(key, decision.to_owned())])
        .unwrap();
}

#[test]
fn a_deny_remembered_before_its_program_was_known_as_a_shell_denies_and_is_logged_as_decided_by_it()
{
    let fixture = Fixture::new();
    // A Standing approval covering shells would let `cargo` run unasked.
    let own = fixture
        .shared
        .workspace()
        .agent_settings(fixture.vault)
        .unwrap()
        .pairing(&fixture.claude)
        .unwrap()
        .group();
    fixture
        .shared
        .workspace()
        .set_standing_approval(
            fixture.vault,
            &fixture.claude,
            StandingApproval {
                group: own,
                ends_at: None,
                shells: true,
            },
        )
        .unwrap();
    remembered_before_it_was_listed(&fixture, "cargo", "deny");

    fixture.run("cargo").unwrap_err();

    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Denied,
            Some(DecidingRule::AgentAccessDecision)
        )]
    );
    assert!(fixture.approver.prompts().is_empty());
}

#[test]
fn an_allow_remembered_before_its_program_was_known_as_a_shell_asks_and_is_logged_as_decided_by_the_prompt()
 {
    let fixture = Fixture::new();
    remembered_before_it_was_listed(&fixture, "cargo", "allow");
    fixture.approver.answer(Approval::Allow { remember: true });

    fixture.run("cargo").unwrap();

    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Allowed,
            Some(DecidingRule::Prompt)
        )]
    );
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(!prompts[0].can_remember);
}

#[test]
fn a_reveal_is_logged_as_decided_by_the_prompt_or_by_a_policy_that_denies() {
    let fixture = Fixture::new();
    fixture
        .shared
        .workspace()
        .set_agents_may_reveal(fixture.vault, fixture.github, true)
        .unwrap();
    fixture.approver.answer(Approval::Allow { remember: false });
    fixture
        .handle(AgentRequest::Reveal(
            "Agents/claude/GitHub#password".to_owned(),
        ))
        .unwrap();
    fixture.set_policy(DefaultAgentPolicy::Deny);
    fixture
        .handle(AgentRequest::Reveal(
            "Agents/claude/GitHub#password".to_owned(),
        ))
        .unwrap_err();

    assert_eq!(
        fixture.decided(),
        [
            (
                AuditAction::Reveal,
                AuditOutcome::Allowed,
                Some(DecidingRule::Prompt)
            ),
            (
                AuditAction::Reveal,
                AuditOutcome::Denied,
                Some(DecidingRule::DefaultAgentPolicy)
            ),
        ]
    );
}

#[test]
fn a_gateways_resolve_is_logged_as_decided_by_its_groups_standing_approval_whatever_the_policy() {
    let fixture = Fixture::new();
    fixture.set_policy(DefaultAgentPolicy::Deny);
    let audit: Arc<dyn AuditSink> = fixture.audit.clone();
    let gateway = GatewaySession::new(fixture.agentes.clone(), audit);

    gateway
        .resolve(
            &*fixture.shared,
            &reference(fixture.login),
            &asking_for("password"),
        )
        .unwrap();

    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Resolve,
            AuditOutcome::Allowed,
            Some(DecidingRule::StandingApproval)
        )]
    );
}

#[test]
fn records_no_rule_decided_name_none() {
    let fixture = Fixture::new();
    let audit: Arc<dyn AuditSink> = fixture.audit.clone();
    let gateway = GatewaySession::new(fixture.agentes.clone(), audit);

    fixture.handle(AgentRequest::ListSecrets).unwrap();
    fixture
        .handle(AgentRequest::CreateEntry(CreateEntry {
            title: "Database".to_owned(),
            ..CreateEntry::default()
        }))
        .unwrap();
    // Refused for its host before anything is decided.
    fixture.network.resolves("evil.example", &["203.0.113.9"]);
    fixture.http("evil.example").unwrap_err();
    gateway.list(&*fixture.shared).unwrap();
    gateway
        .resolve(&*fixture.shared, &"00".repeat(16), &asking_for("password"))
        .unwrap_err();

    assert_eq!(
        fixture.decided(),
        [
            (AuditAction::List, AuditOutcome::Allowed, None),
            (AuditAction::Create, AuditOutcome::Allowed, None),
            (AuditAction::HttpRequest, AuditOutcome::Denied, None),
            (AuditAction::List, AuditOutcome::Allowed, None),
            (AuditAction::Resolve, AuditOutcome::Denied, None),
        ]
    );
}

#[test]
fn the_log_file_names_the_deciding_rule_and_never_a_value() {
    let fixture = Fixture::new();
    let log = fixture.file.audit_log();
    let audit: Arc<dyn AuditSink> = log.clone();
    fixture.approver.answer(Approval::Allow { remember: true });
    let session = AgentSession::new(fixture.claude.clone(), audit.clone())
        .with_approver(fixture.approver.clone());
    let run = || {
        session.handle(
            &*fixture.shared,
            AgentRequest::UseSecrets(UseSecrets {
                references: vec!["Agents/claude/GitHub#password".to_owned()],
                command: vec!["gh".to_owned()],
            }),
        )
    };
    run().unwrap();
    run().unwrap();
    GatewaySession::new(fixture.agentes.clone(), audit)
        .resolve(
            &*fixture.shared,
            &reference(fixture.login),
            &asking_for("password"),
        )
        .unwrap();

    let written = std::fs::read_to_string(log.path()).unwrap();
    let rules: Vec<serde_json::Value> = written
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["decided_by"].clone())
        .collect();
    assert_eq!(
        rules,
        ["prompt", "agent_access_decision", "standing_approval"].map(serde_json::Value::from)
    );
    assert!(
        !written.contains(TOKEN),
        "a value is in the log:\n{written}"
    );
    // Records from before the rule was logged, and rules a later keefast logs, still read.
    assert_eq!(log.read(10).unwrap().len(), 3);
    let older: AuditRecord = serde_json::from_str(
        r#"{"time":1,"pairing":"claude","pairing_id":"ab","action":"use","outcome":"allowed"}"#,
    )
    .unwrap();
    assert_eq!(older.decided_by, None);
    let later: AuditRecord = serde_json::from_str(
        r#"{"time":1,"pairing":"claude","pairing_id":"ab","action":"use","outcome":"allowed","decided_by":"a_later_rule"}"#,
    )
    .unwrap();
    assert_eq!(later.decided_by, Some(DecidingRule::Other));
    // A gateway's resolve an older keefast logged as allowed by its Groups was allowed by the
    // Standing approval they carry.
    let gateway: AuditRecord = serde_json::from_str(
        r#"{"time":1,"pairing":"agentes","pairing_id":"cd","kind":"gateway","action":"resolve","outcome":"allowed","decided_by":"gateway_groups"}"#,
    )
    .unwrap();
    assert_eq!(gateway.decided_by, Some(DecidingRule::StandingApproval));
}

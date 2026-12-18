//! Always ask (ADR 0016 "One order decides", spec #213 "Always ask"): an Entry marked so asks the
//! user on every use by any pairing, whatever a remembered Agent access decision (allow or deny),
//! a Standing approval (with or without its shells box) or the Default agent policy would say.
//! Its prompt offers to allow once or deny, never to remember, and with no Approver online the
//! use is denied at once. An Entry also Hidden from Agents is unknown, so nothing is asked about
//! it. A gateway's resolve of a marked Entry asks too, whatever the Standing approval its Groups
//! carry. Each use is logged as decided by Always ask, never with a value.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use keefast_agent::gateway::{GatewayError, GatewaySession, Resolve, Unapproved, reference};
use keefast_agent::http::HttpRequest;
use keefast_agent::{
    AgentDecision, AgentError, AgentPairingId, AgentPrompt, AgentRequest, AgentSession,
    AgentSettingsExt, AgentUse, Approval, ApproverHub, AuditAction, AuditOutcome, AuditRecord,
    AuditSink, DecidingRule, DefaultAgentPolicy, StandingApproval, StandingApprovalsExt,
    UseSecrets,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::VaultId;
use secrecy::{ExposeSecret, SecretString};
use support::{
    FakeApprover, FakeClock, FakeNetwork, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile,
};

const TOKEN: &str = "ghp_the-github-token-value";
const NPM: &str = "npm_the-npm-token-value";
const START: u64 = 1_900_000_000;

/// A Vault whose Agent pairing `claude` has `GitHub` and `npm` in its own subgroup, `GitHub`
/// allowed to go to api.github.com, and whose Gateway pairing `agentes` has a login in its own.
struct Fixture {
    shared: Arc<SharedVault>,
    vault: VaultId,
    claude: AgentPairingId,
    /// claude's own subgroup, which holds `GitHub` and `npm`.
    claude_group: GroupId,
    github: EntryId,
    npm: EntryId,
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
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(START));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![], false)
            .unwrap();
        let github = add(
            &mut workspace,
            vault,
            claude.pairing.group(),
            "GitHub",
            TOKEN,
        );
        let npm = add(&mut workspace, vault, claude.pairing.group(), "npm", NPM);
        workspace
            .set_agent_allowed_hosts(vault, github, &["api.github.com".to_owned()])
            .unwrap();
        let agentes = workspace
            .create_gateway_pairing(vault, "agentes", vec![], false)
            .unwrap();
        let login = workspace
            .create_entry(
                vault,
                agentes.pairing.group(),
                &EntryFields {
                    title: "github".to_owned(),
                    username: "bot".to_owned(),
                    password: SecretString::from(TOKEN.to_owned()),
                    url: "https://github.com".to_owned(),
                    ..EntryFields::default()
                },
            )
            .unwrap();
        let network = FakeNetwork::new();
        network.resolves("api.github.com", &["140.82.112.6"]);
        network.answers("https://api.github.com/user", 200, &[], b"{}");
        Self {
            shared: SharedVault::new(workspace, vault),
            vault,
            claude: claude.pairing.id().clone(),
            claude_group: claude.pairing.group(),
            github,
            npm,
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

    fn gateway(&self) -> GatewaySession {
        let audit: Arc<dyn AuditSink> = self.audit.clone();
        GatewaySession::new(self.agentes.clone(), audit).with_approver(self.approver.clone())
    }

    fn run_with(&self, references: &[&str], program: &str) -> Result<Vec<String>, AgentError> {
        self.session()
            .handle(
                &*self.shared,
                AgentRequest::UseSecrets(UseSecrets {
                    references: references.iter().map(|r| (*r).to_owned()).collect(),
                    command: vec![program.to_owned()],
                }),
            )
            .map(|reply| {
                reply
                    .into_values()
                    .iter()
                    .map(|value| value.value().to_owned())
                    .collect()
            })
    }

    fn run(&self, program: &str) -> Result<Vec<String>, AgentError> {
        self.run_with(&["Agents/claude/GitHub#password"], program)
    }

    fn http(&self) -> Result<(), AgentError> {
        self.session()
            .handle(
                &*self.shared,
                AgentRequest::Http(HttpRequest {
                    method: "GET".to_owned(),
                    url: "https://api.github.com/user".to_owned(),
                    headers: BTreeMap::from([(
                        "Authorization".to_owned(),
                        "Bearer {{secret:Agents/claude/GitHub#password}}".to_owned(),
                    )]),
                    ..HttpRequest::default()
                }),
            )
            .map(drop)
    }

    fn mark(&self, entry: EntryId, always_ask: bool) {
        self.shared
            .workspace()
            .set_always_ask(self.vault, entry, always_ask)
            .unwrap();
    }

    fn remember(&self, entry: EntryId, agent_use: AgentUse, decision: AgentDecision) {
        self.shared
            .workspace()
            .remember_agent_decision(self.vault, entry, &self.claude, &agent_use, decision)
            .unwrap();
    }

    /// Gives claude a Standing approval with no end on its own subgroup, which holds `GitHub`.
    fn approve(&self, shells: bool) {
        self.shared
            .workspace()
            .set_standing_approval(
                self.vault,
                &self.claude,
                StandingApproval {
                    group: self.claude_group,
                    ends_at: None,
                    shells,
                },
            )
            .unwrap();
    }

    fn hide(&self, entry: EntryId) {
        self.shared
            .workspace()
            .set_entry_hidden_from_agents(self.vault, entry, true)
            .unwrap();
    }

    fn set_policy(&self, policy: DefaultAgentPolicy) {
        self.shared
            .workspace()
            .set_default_agent_policy(self.vault, policy)
            .unwrap();
    }

    fn prompts(&self) -> Vec<AgentPrompt> {
        self.approver.prompts()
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
    title: &str,
    password: &str,
) -> EntryId {
    let fields = EntryFields {
        title: title.to_owned(),
        password: SecretString::from(password.to_owned()),
        ..EntryFields::default()
    };
    workspace.create_entry(vault, group, &fields).unwrap()
}

fn gh() -> AgentUse {
    AgentUse::Program("gh".to_owned())
}

fn asking_for(field: &str) -> Resolve {
    serde_json::from_value(serde_json::json!({ "field": field })).unwrap()
}

#[test]
fn an_always_ask_entry_asks_on_every_use_even_with_a_remembered_allow() {
    let fixture = Fixture::new();
    fixture.remember(fixture.github, gh(), AgentDecision::Allow);
    fixture.remember(
        fixture.github,
        AgentUse::Host("api.github.com".to_owned()),
        AgentDecision::Allow,
    );
    // Remembered: no prompt.
    fixture.run("gh").unwrap();
    assert!(fixture.prompts().is_empty());

    fixture.mark(fixture.github, true);
    for _ in 0..3 {
        fixture.approver.answer(Approval::Allow { remember: false });
    }
    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);
    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);
    fixture.http().unwrap();

    let asked: Vec<(String, Option<String>)> = fixture
        .prompts()
        .into_iter()
        .map(|prompt| (prompt.program, prompt.host))
        .collect();
    assert_eq!(
        asked,
        [
            ("gh".to_owned(), None),
            ("gh".to_owned(), None),
            (
                "api.github.com".to_owned(),
                Some("api.github.com".to_owned())
            ),
        ]
    );
}

#[test]
fn its_prompt_offers_allow_once_and_deny_only_and_says_the_entry_is_marked() {
    let fixture = Fixture::new();
    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: false });
    fixture.approver.answer(Approval::Allow { remember: false });

    fixture.run("gh").unwrap();
    fixture.http().unwrap();

    let prompts = fixture.prompts();
    assert_eq!(prompts.len(), 2);
    for prompt in prompts {
        assert!(!prompt.can_remember, "{prompt:?}");
        assert!(prompt.always_ask, "{prompt:?}");
    }
}

#[test]
fn an_answer_at_an_always_ask_prompt_is_never_remembered_even_if_the_approver_asks_to() {
    let fixture = Fixture::new();
    // The user had allowed gh; at the Always ask prompt they deny it and ask to remember that.
    fixture.remember(fixture.github, gh(), AgentDecision::Allow);
    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Deny { remember: true });
    fixture.approver.answer(Approval::Allow { remember: true });

    assert!(matches!(fixture.run("gh"), Err(AgentError::Denied { .. })));
    fixture.run("terraform").unwrap();

    // With the mark off, the old allow for gh still answers, and terraform, never remembered,
    // asks: with nobody to answer, it is refused.
    fixture.mark(fixture.github, false);
    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);
    assert!(matches!(
        fixture.run("terraform"),
        Err(AgentError::NotAllowed { .. })
    ));
    assert_eq!(fixture.prompts().len(), 3);
    let reasons: Vec<Option<String>> = fixture
        .records()
        .into_iter()
        .map(|record| record.reason)
        .collect();
    assert_eq!(
        reasons[..2],
        [
            Some("denied once at a prompt".to_owned()),
            Some("allowed once at a prompt".to_owned()),
        ]
    );
}

#[test]
fn with_no_approver_online_an_always_ask_use_is_denied_at_once() {
    let fixture = Fixture::new();
    fixture.remember(fixture.github, gh(), AgentDecision::Allow);
    fixture.mark(fixture.github, true);

    // The scripted Approver has nothing to answer: as if none were online.
    let error = fixture.run("gh").unwrap_err();
    assert!(
        matches!(error, AgentError::AlwaysAskWithNoApprover { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("Always ask"), "{error}");
    // Asked once, answered at once that nobody can be asked: not left to time out.
    assert_eq!(fixture.prompts().len(), 1);
    let record = fixture.records().pop().unwrap();
    assert_eq!(record.outcome, AuditOutcome::Denied);
    assert_eq!(record.reason.as_deref(), Some("no Approver to ask"));
    assert_eq!(record.time, START as i64);

    // A Headless host's hub with no Approver connected doesn't wait out its timeout either,
    // however long it is.
    let hub = ApproverHub::with_timeout(std::time::Duration::from_secs(24 * 60 * 60));
    let audit: Arc<dyn AuditSink> = fixture.audit.clone();
    let error = AgentSession::new(fixture.claude.clone(), audit)
        .with_approver(hub)
        .handle(
            &*fixture.shared,
            AgentRequest::UseSecrets(UseSecrets {
                references: vec!["Agents/claude/GitHub#password".to_owned()],
                command: vec!["gh".to_owned()],
            }),
        )
        .unwrap_err();
    assert!(
        matches!(error, AgentError::AlwaysAskWithNoApprover { .. }),
        "{error:?}"
    );
}

#[test]
fn the_mark_asks_whatever_the_default_agent_policy_says() {
    let fixture = Fixture::new();
    fixture.mark(fixture.github, true);
    fixture.set_policy(DefaultAgentPolicy::Deny);
    fixture.approver.answer(Approval::Allow { remember: false });

    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);
    assert_eq!(fixture.prompts().len(), 1);

    fixture.set_policy(DefaultAgentPolicy::Ask);
    fixture.approver.answer(Approval::Deny { remember: false });
    assert!(matches!(fixture.run("gh"), Err(AgentError::Denied { .. })));
    assert_eq!(fixture.prompts().len(), 2);
    assert!(
        fixture
            .records()
            .iter()
            .all(|record| record.decided_by == Some(DecidingRule::AlwaysAsk))
    );
}

#[test]
fn in_a_vault_migrated_from_always_allow_an_always_ask_entry_still_asks_every_time() {
    let fixture = Fixture::new();
    {
        // The Default agent policy of always allow an older keefast stored, migrated as a host
        // does on unlock and after a Merge.
        let mut workspace = fixture.shared.workspace();
        workspace
            .set_vault_custom_data(
                fixture.vault,
                &[(
                    "keefast_DEFAULT_AGENT_POLICY".to_owned(),
                    "allow".to_owned(),
                )],
            )
            .unwrap();
        assert!(workspace.migrate_always_allow(fixture.vault).unwrap());
    }
    // Unmarked, the migrated Standing approval allows gh without asking.
    fixture.run("gh").unwrap();
    assert!(fixture.prompts().is_empty());

    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: true });
    fixture.approver.answer(Approval::Allow { remember: true });
    fixture.run("gh").unwrap();
    fixture.run("gh").unwrap();

    let prompts = fixture.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .all(|prompt| !prompt.can_remember && prompt.always_ask)
    );
    assert_eq!(
        fixture.decided(),
        [
            (
                AuditAction::Use,
                AuditOutcome::Allowed,
                Some(DecidingRule::StandingApproval)
            ),
            (
                AuditAction::Use,
                AuditOutcome::Allowed,
                Some(DecidingRule::AlwaysAsk)
            ),
            (
                AuditAction::Use,
                AuditOutcome::Allowed,
                Some(DecidingRule::AlwaysAsk)
            ),
        ]
    );
}

#[test]
fn a_shell_using_an_always_ask_entry_still_asks_and_never_remembers() {
    let fixture = Fixture::new();
    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: true });

    fixture.run("bash").unwrap();

    let prompt = &fixture.prompts()[0];
    assert!(!prompt.can_remember);
    assert!(prompt.always_ask);
}

#[test]
fn a_run_naming_several_entries_asks_only_about_the_always_ask_ones() {
    let fixture = Fixture::new();
    fixture.remember(fixture.github, gh(), AgentDecision::Allow);
    fixture.remember(fixture.npm, gh(), AgentDecision::Allow);
    fixture.mark(fixture.npm, true);
    fixture.approver.answer(Approval::Allow { remember: false });

    let values = fixture
        .run_with(
            &[
                "Agents/claude/GitHub#password",
                "Agents/claude/npm#password",
            ],
            "gh",
        )
        .unwrap();

    assert_eq!(values, [TOKEN, NPM]);
    let asked: Vec<String> = fixture
        .prompts()
        .into_iter()
        .map(|prompt| prompt.entry_title)
        .collect();
    assert_eq!(asked, ["npm"]);
    // Each Entry's use is logged with the rule that decided it; the asked one may be logged first.
    let mut decided: Vec<(String, AuditAction, AuditOutcome, Option<DecidingRule>)> = fixture
        .records()
        .into_iter()
        .map(|record| {
            let title = record.entry.map(|entry| entry.title).unwrap_or_default();
            (title, record.action, record.outcome, record.decided_by)
        })
        .collect();
    decided.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        decided,
        [
            (
                "GitHub".to_owned(),
                AuditAction::Use,
                AuditOutcome::Allowed,
                Some(DecidingRule::AgentAccessDecision)
            ),
            (
                "npm".to_owned(),
                AuditAction::Use,
                AuditOutcome::Allowed,
                Some(DecidingRule::AlwaysAsk)
            ),
        ]
    );

    // Denied at the prompt: the whole run is refused, the other Entry's allow notwithstanding.
    fixture.approver.answer(Approval::Deny { remember: false });
    assert!(matches!(
        fixture.run_with(&["Agents/claude/GitHub#password", "Agents/claude/npm#password"], "gh"),
        Err(AgentError::Denied { reference, .. }) if reference == "Agents/claude/npm#password"
    ));
}

#[test]
fn each_always_ask_use_is_logged_as_decided_by_always_ask_and_never_with_a_value() {
    let fixture = Fixture::new();
    let log = fixture.file.audit_log();
    let audit: Arc<dyn AuditSink> = log.clone();
    let session = AgentSession::new(fixture.claude.clone(), audit)
        .with_approver(fixture.approver.clone())
        .with_transport(fixture.network.clone());
    fixture.remember(fixture.github, gh(), AgentDecision::Allow);
    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: true });
    fixture.approver.answer(Approval::Deny { remember: false });
    fixture.approver.answer(Approval::Unanswered);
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
    run().unwrap_err();
    run().unwrap_err();
    // Nothing left to answer: no Approver is online.
    run().unwrap_err();

    let written = std::fs::read_to_string(log.path()).unwrap();
    let lines: Vec<serde_json::Value> = written
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let logged: Vec<(&str, &str, &str)> = lines
        .iter()
        .map(|line| {
            (
                line["outcome"].as_str().unwrap(),
                line["decided_by"].as_str().unwrap(),
                line["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        logged,
        [
            ("allowed", "always_ask", "allowed once at a prompt"),
            ("denied", "always_ask", "denied once at a prompt"),
            ("denied", "always_ask", "nobody answered the prompt in time"),
            ("denied", "always_ask", "no Approver to ask"),
        ]
    );
    assert!(
        !written.contains(TOKEN),
        "a value is in the log:\n{written}"
    );
}

#[test]
fn the_mark_never_loosens_reveal_secret() {
    let fixture = Fixture::new();
    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: false });
    let reveal = || {
        fixture.session().handle(
            &*fixture.shared,
            AgentRequest::Reveal("Agents/claude/GitHub#password".to_owned()),
        )
    };

    // Not marked Agents may reveal: refused, without asking.
    assert!(matches!(reveal(), Err(AgentError::NotRevealable(_))));
    assert!(fixture.prompts().is_empty());

    // Marked, but the Default agent policy denies: refused, without asking.
    fixture
        .shared
        .workspace()
        .set_agents_may_reveal(fixture.vault, fixture.github, true)
        .unwrap();
    fixture.set_policy(DefaultAgentPolicy::Deny);
    assert!(matches!(reveal(), Err(AgentError::Denied { .. })));
    assert!(fixture.prompts().is_empty());
}

#[test]
fn a_gateways_resolve_of_an_always_ask_entry_asks_whatever_its_groups_standing_approval_allows() {
    let fixture = Fixture::new();
    let gateway = fixture.gateway();
    let item = reference(fixture.login);
    let resolve = || gateway.resolve(&*fixture.shared, &item, &asking_for("password"));
    // Unmarked, the Standing approval its own subgroup carries allows it without asking.
    assert_eq!(resolve().unwrap().expose_secret(), TOKEN);
    assert!(fixture.prompts().is_empty());

    fixture.mark(fixture.login, true);
    fixture.approver.answer(Approval::Allow { remember: true });
    assert_eq!(resolve().unwrap().expose_secret(), TOKEN);
    // Nothing was remembered: with no Approver online, the next resolve is refused at once.
    assert_eq!(
        resolve().unwrap_err(),
        GatewayError::NotApproved(Unapproved::NoApprover)
    );

    let prompts = fixture.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .all(|prompt| prompt.always_ask && prompt.resolve && !prompt.can_remember)
    );
    // Still listed: only its value waits for the user.
    assert_eq!(gateway.list(&*fixture.shared).unwrap().items.len(), 1);
    let by_approval = Some(DecidingRule::StandingApproval);
    let by_always_ask = Some(DecidingRule::AlwaysAsk);
    assert_eq!(
        fixture.decided(),
        [
            (AuditAction::Resolve, AuditOutcome::Allowed, by_approval),
            (AuditAction::Resolve, AuditOutcome::Allowed, by_always_ask),
            (AuditAction::Resolve, AuditOutcome::Denied, by_always_ask),
            (AuditAction::List, AuditOutcome::Allowed, None),
        ]
    );
}

#[test]
fn under_a_standing_approval_an_always_ask_entry_asks_every_time_and_is_never_remembered() {
    let fixture = Fixture::new();
    fixture.approve(false);
    // Unmarked, the Standing approval allows gh without asking.
    fixture.run("gh").unwrap();
    assert!(fixture.prompts().is_empty());

    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: true });
    fixture.approver.answer(Approval::Allow { remember: true });
    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);
    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);

    let prompts = fixture.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .all(|prompt| !prompt.can_remember && prompt.always_ask)
    );
    let by_approval = Some(DecidingRule::StandingApproval);
    let by_always_ask = Some(DecidingRule::AlwaysAsk);
    assert_eq!(
        fixture.decided(),
        [
            (AuditAction::Use, AuditOutcome::Allowed, by_approval),
            (AuditAction::Use, AuditOutcome::Allowed, by_always_ask),
            (AuditAction::Use, AuditOutcome::Allowed, by_always_ask),
        ]
    );
    // Nothing was remembered: with no Approver online, the next use is denied at once.
    assert!(matches!(
        fixture.run("gh"),
        Err(AgentError::AlwaysAskWithNoApprover { .. })
    ));
}

#[test]
fn under_a_standing_approval_with_its_shells_box_an_always_ask_entry_still_asks_for_a_shell() {
    let fixture = Fixture::new();
    fixture.approve(true);
    // Unmarked, the shells box lets bash run without asking.
    fixture.run("bash").unwrap();
    assert!(fixture.prompts().is_empty());

    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Deny { remember: true });
    assert!(matches!(
        fixture.run("bash"),
        Err(AgentError::Denied { .. })
    ));

    let prompt = &fixture.prompts()[0];
    assert!(!prompt.can_remember);
    assert!(prompt.always_ask);
    assert_eq!(
        fixture.decided(),
        [
            (
                AuditAction::Use,
                AuditOutcome::Allowed,
                Some(DecidingRule::StandingApproval)
            ),
            (
                AuditAction::Use,
                AuditOutcome::Denied,
                Some(DecidingRule::AlwaysAsk)
            ),
        ]
    );
}

#[test]
fn a_remembered_deny_does_not_answer_for_an_always_ask_entry_the_user_is_asked() {
    let fixture = Fixture::new();
    fixture.remember(fixture.github, gh(), AgentDecision::Deny);
    fixture.mark(fixture.github, true);
    fixture.approver.answer(Approval::Allow { remember: false });

    // Always ask comes first, so the user is asked, and may allow this use.
    assert_eq!(fixture.run("gh").unwrap(), [TOKEN]);
    assert_eq!(fixture.prompts().len(), 1);
    assert_eq!(
        fixture.records().last().unwrap().decided_by,
        Some(DecidingRule::AlwaysAsk)
    );

    // The deny was kept, and answers again once the mark is off.
    fixture.mark(fixture.github, false);
    assert!(matches!(fixture.run("gh"), Err(AgentError::Denied { .. })));
    assert_eq!(
        fixture.records().last().unwrap().decided_by,
        Some(DecidingRule::AgentAccessDecision)
    );
    assert_eq!(fixture.prompts().len(), 1);
}

#[test]
fn an_always_ask_entry_hidden_from_agents_is_unknown_and_never_asked_about() {
    let fixture = Fixture::new();
    fixture.mark(fixture.github, true);
    fixture.hide(fixture.github);
    fixture.mark(fixture.login, true);
    fixture.hide(fixture.login);
    fixture.approver.answer(Approval::Allow { remember: false });

    assert!(matches!(
        fixture.run("gh"),
        Err(AgentError::UnknownReference(_))
    ));
    let refused = fixture
        .gateway()
        .resolve(
            &*fixture.shared,
            &reference(fixture.login),
            &asking_for("password"),
        )
        .unwrap_err();

    assert_eq!(refused, GatewayError::NotFound);
    assert!(fixture.prompts().is_empty());
    assert!(
        fixture
            .records()
            .iter()
            .all(|record| record.decided_by.is_none()),
        "{:?}",
        fixture.decided()
    );
}

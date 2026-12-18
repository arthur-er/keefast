//! "May write in its scope" through `AgentSession` and `GatewaySession` (spec Seam 1, ADR 0016
//! "Writes are narrow unless the user widens them", #213 stories 21, 39 and 45 to 50).
//!
//! Without the switch, a pairing writes only directly in its own subgroup, as it always did.
//! With it, and the create right, `store` and `create_entry`, and a gateway's create and change
//! login, also write anywhere in its Pairing scope. Each such write is decided by the write
//! decision: a Standing approval lets it run unattended, otherwise the user is asked, or the
//! Default agent policy denies it, and an Entry marked Always ask is always asked about, in the
//! own subgroup too. A remembered Agent access decision names a program or host, which a write
//! doesn't, so none applies. A change keeps the Entry's previous version in its history and
//! changes only the field asked for. Nothing Hidden from Agents, in the Recycle Bin or outside
//! the scope is ever written, asked about, or told apart from what doesn't exist.

mod support;

use std::sync::{Arc, MutexGuard};

use keefast_agent::gateway::{GatewayError, GatewaySession, LoginChange, NewLogin};
use keefast_agent::{
    AgentDecision, AgentError, AgentPairingId, AgentRequest, AgentSession, AgentSettingsExt,
    AgentUse, Approval, AuditAction, AuditOutcome, AuditRecord, CreateEntry, DecidingRule,
    DefaultAgentPolicy, StandingApproval, StandingApprovalsExt, StoreSecret, WrittenEntry,
};
use keefast_core::{Attachment, CustomField, Entry, EntryFields, EntryId, GroupId};
use keefast_workspace::{Clipboard, UnsavedLock, VaultId, Workspace};
use secrecy::{ExposeSecret, SecretString};
use support::{FakeApprover, FakeClock, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile};
use zeroize::Zeroizing;

/// A Vault whose Agent group, `Agents`, holds the own subgroups of the Agent pairings `claude`
/// (which may create Entries) and `codex` (which may not), and of the Gateway pairing `agentes`
/// (which may write). Each is given the Group `Dev`, which holds the login `GitHub`, the
/// subgroup `Dev/CI`, the subgroup `Dev/Private`, Hidden from Agents, with the login `deploy
/// key`, and the login `Bank`, Hidden from Agents itself. `Personal`, outside every scope, holds
/// `Mail`. Nobody may write in its scope until a test says so, and the Default agent policy
/// asks.
struct Fixture {
    shared: Arc<SharedVault>,
    vault: VaultId,
    claude: AgentSession,
    codex: AgentSession,
    gateway: GatewaySession,
    audit: Arc<MemoryAudit>,
    approver: Arc<FakeApprover>,
    dev: GroupId,
    ci: GroupId,
    private: GroupId,
    personal: GroupId,
    github: EntryId,
    deploy_key: EntryId,
    bank: EntryId,
    mail: EntryId,
    _file: VaultFile,
}

impl Fixture {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        let ci = workspace.create_group(vault, dev, "CI").unwrap();
        let private = workspace.create_group(vault, dev, "Private").unwrap();
        let personal = workspace.create_group(vault, root, "Personal").unwrap();
        let github = workspace
            .create_entry(
                vault,
                dev,
                &EntryFields {
                    title: "GitHub".to_owned(),
                    username: "octocat".to_owned(),
                    password: SecretString::from("old-password".to_owned()),
                    url: "https://github.com".to_owned(),
                    notes: "rotate yearly".to_owned(),
                    tags: vec!["work".to_owned()],
                    custom_fields: vec![CustomField {
                        name: "Account".to_owned(),
                        value: SecretString::from("acct_1".to_owned()),
                        protected: false,
                    }],
                    attachments: vec![Attachment::new("key.pem", b"PEM".to_vec())],
                    ..EntryFields::default()
                },
            )
            .unwrap();
        let login = |title: &str| EntryFields {
            title: title.to_owned(),
            username: format!("{title}-user"),
            password: SecretString::from(format!("{title}-value")),
            url: "https://example.com".to_owned(),
            ..EntryFields::default()
        };
        let deploy_key = workspace
            .create_entry(vault, private, &login("deploy key"))
            .unwrap();
        let bank = workspace.create_entry(vault, dev, &login("Bank")).unwrap();
        let mail = workspace
            .create_entry(vault, personal, &login("Mail"))
            .unwrap();
        workspace
            .set_group_hidden_from_agents(vault, private, true)
            .unwrap();
        workspace
            .set_entry_hidden_from_agents(vault, bank, true)
            .unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![dev], true)
            .unwrap()
            .pairing;
        let codex = workspace
            .create_agent_pairing(vault, "codex", vec![dev], false)
            .unwrap()
            .pairing;
        let agentes = workspace
            .create_gateway_pairing(vault, "agentes", vec![dev], true)
            .unwrap()
            .pairing;
        let audit = Arc::new(MemoryAudit::default());
        let approver = FakeApprover::answering([]);
        Self {
            claude: AgentSession::new(claude.id().clone(), audit.clone())
                .with_approver(approver.clone()),
            codex: AgentSession::new(codex.id().clone(), audit.clone())
                .with_approver(approver.clone()),
            gateway: GatewaySession::new(agentes.id().clone(), audit.clone()),
            audit,
            approver,
            dev,
            ci,
            private,
            personal,
            github,
            deploy_key,
            bank,
            mail,
            shared: SharedVault::new(workspace, vault),
            vault,
            _file: file,
        }
    }

    fn workspace(&self) -> MutexGuard<'_, Workspace> {
        self.shared.workspace()
    }

    fn write_in_scope(&self, session: &AgentSessionOrGateway, on: bool) {
        let pairing = session.pairing().clone();
        self.workspace()
            .set_may_write_in_scope(self.vault, &pairing, on)
            .unwrap();
    }

    fn claude_writes_in_scope(&self) {
        self.write_in_scope(&AgentSessionOrGateway::Agent(self.claude.clone()), true);
    }

    fn gateway_writes_in_scope(&self) {
        self.write_in_scope(&AgentSessionOrGateway::Gateway(self.gateway.clone()), true);
    }

    fn approve(&self, pairing: &AgentPairingId, group: GroupId) {
        self.workspace()
            .set_standing_approval(
                self.vault,
                pairing,
                StandingApproval {
                    group,
                    ends_at: None,
                    shells: false,
                },
            )
            .unwrap();
    }

    fn store(&self, reference: &str, value: &str) -> Result<WrittenEntry, AgentError> {
        self.store_as(&self.claude, reference, value)
    }

    fn store_as(
        &self,
        session: &AgentSession,
        reference: &str,
        value: &str,
    ) -> Result<WrittenEntry, AgentError> {
        let request = StoreSecret::new(reference.to_owned(), Zeroizing::new(value.to_owned()));
        session
            .handle(&*self.shared, AgentRequest::Store(request))
            .map(|reply| reply.into_written().unwrap())
    }

    fn create_in(&self, group: &str, title: &str) -> Result<WrittenEntry, AgentError> {
        self.create_as(&self.claude, Some(group), title)
    }

    fn create_as(
        &self,
        session: &AgentSession,
        group: Option<&str>,
        title: &str,
    ) -> Result<WrittenEntry, AgentError> {
        let request = CreateEntry {
            title: title.to_owned(),
            group: group.map(str::to_owned),
            ..CreateEntry::default()
        };
        session
            .handle(&*self.shared, AgentRequest::CreateEntry(request))
            .map(|reply| reply.into_written().unwrap())
    }

    fn create_login(&self, body: serde_json::Value) -> Result<String, GatewayError> {
        let login: NewLogin = serde_json::from_value(body).unwrap();
        self.gateway
            .create_login(&*self.shared, &login)
            .map(|item| item.reference)
    }

    fn update_login(&self, entry: EntryId, body: serde_json::Value) -> Result<(), GatewayError> {
        let change: LoginChange = serde_json::from_value(body).unwrap();
        self.gateway
            .update_login(&*self.shared, &entry.to_hex(), &change)
            .map(|_| ())
    }

    fn entry(&self, entry: EntryId) -> Entry {
        self.workspace().entry(self.vault, entry).unwrap().clone()
    }

    fn password_of(&self, entry: EntryId) -> String {
        self.entry(entry).password().expose_secret().to_owned()
    }

    fn titles_in(&self, group: GroupId) -> Vec<String> {
        let workspace = self.workspace();
        let mut titles: Vec<String> = workspace
            .group(self.vault, group)
            .unwrap()
            .entries()
            .iter()
            .map(|entry| entry.title().to_owned())
            .collect();
        titles.sort();
        titles
    }

    /// Every Entry and Group of the Vault, by title or name, with each Entry's password and how
    /// many versions its history keeps: what a refused write must leave as it was.
    fn snapshot(&self) -> Vec<String> {
        fn walk(group: &keefast_core::Group, into: &mut Vec<String>) {
            into.push(format!("group {}", group.name()));
            for entry in group.entries() {
                into.push(format!(
                    "{} {} {}",
                    entry.title(),
                    entry.password().expose_secret(),
                    entry.history().len()
                ));
            }
            for child in group.groups() {
                walk(child, into);
            }
        }
        let workspace = self.workspace();
        let mut into = Vec::new();
        walk(
            workspace.readable_vault(self.vault).unwrap().vault().root(),
            &mut into,
        );
        into
    }

    fn records(&self) -> Vec<AuditRecord> {
        self.audit.records()
    }

    fn last_record(&self) -> AuditRecord {
        self.records().pop().unwrap()
    }
}

fn lock(shared: &SharedVault, vault: VaultId) {
    let mut workspace = shared.workspace();
    let _ = workspace.lock_vault(vault, &mut NoClipboard);
    let _ = workspace.answer_lock(vault, UnsavedLock::Discard);
}

/// Either kind of session, for turning its pairing's switch.
enum AgentSessionOrGateway {
    Agent(AgentSession),
    Gateway(GatewaySession),
}

impl AgentSessionOrGateway {
    fn pairing(&self) -> &AgentPairingId {
        match self {
            Self::Agent(session) => session.pairing(),
            Self::Gateway(session) => session.pairing(),
        }
    }
}

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read_text(&self) -> Option<String> {
        None
    }

    fn write_text(&mut self, _text: &str, _sensitive: bool) {}

    fn clear(&mut self) {}
}

fn allow() -> Approval {
    Approval::Allow { remember: true }
}

// Without the switch.

#[test]
fn without_the_switch_an_agents_writes_outside_its_own_subgroup_are_refused_and_change_nothing() {
    let fixture = Fixture::new();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let before = fixture.snapshot();

    assert_eq!(
        fixture.store("Dev/GitHub#password", "new-password"),
        Err(AgentError::NotOwnEntry("Dev/GitHub#password".to_owned()))
    );
    assert_eq!(
        fixture.store("Dev/CI/npm#token", "minted"),
        Err(AgentError::NotOwnEntry("Dev/CI/npm#token".to_owned()))
    );
    assert_eq!(
        fixture.create_in("Dev/CI", "npm"),
        Err(AgentError::NotOwnEntry("Dev/CI/npm".to_owned()))
    );

    assert_eq!(fixture.snapshot(), before);
    assert!(fixture.approver.prompts().is_empty());
    assert!(fixture.records().iter().all(|record| {
        record.outcome == AuditOutcome::Denied
            && record.reason.as_deref() == Some("outside the pairing's own subgroup")
            && record.decided_by.is_none()
    }));
}

#[test]
fn without_the_switch_a_groups_existence_outside_the_scope_isnt_told_apart() {
    let fixture = Fixture::new();
    let personal = fixture.personal.to_hex();

    // A Group it reaches but may not write in, one outside its scope, a hidden one and one that
    // doesn't exist are all refused alike.
    for group in ["Dev", "Personal", &personal, "Dev/Private", "Nowhere"] {
        assert_eq!(
            fixture.create_in(group, "npm"),
            Err(AgentError::NotOwnEntry(format!("{group}/npm"))),
            "{group}"
        );
    }
}

#[test]
fn without_the_switch_the_own_subgroup_is_written_unasked_as_it_always_was() {
    let fixture = Fixture::new();

    let created = fixture.create_as(&fixture.claude, None, "Fly.io").unwrap();
    let stored = fixture
        .store("Agents/claude/Fly.io#token", "minted")
        .unwrap();
    let by_group = fixture.create_in("Agents/claude", "npm").unwrap();

    assert_eq!(created.reference.path, "Agents/claude/Fly.io");
    assert_eq!(stored.reference.uuid, created.reference.uuid);
    assert_eq!(by_group.reference.path, "Agents/claude/npm");
    assert!(fixture.approver.prompts().is_empty());
    assert!(fixture.records().iter().all(|record| {
        record.outcome == AuditOutcome::Allowed
            && record.decided_by.is_none()
            && record.reason.is_none()
    }));
}

#[test]
fn without_the_switch_a_gateways_writes_outside_its_own_subgroup_are_not_writable() {
    let fixture = Fixture::new();
    let before = fixture.snapshot();

    assert_eq!(
        fixture.update_login(fixture.github, serde_json::json!({ "password": "new" })),
        Err(GatewayError::NotWritable)
    );
    assert_eq!(
        fixture.create_login(serde_json::json!({
            "title": "npm", "password": "p", "group": "Dev/CI",
        })),
        Err(GatewayError::NotWritable)
    );

    assert_eq!(fixture.snapshot(), before);
    let whoami = fixture.gateway.whoami(&*fixture.shared).unwrap();
    assert!(whoami.can_write);
    assert!(!whoami.can_write_in_scope);
}

// With the switch.

#[test]
fn with_the_switch_and_a_standing_approval_an_agent_creates_and_changes_entries_unattended() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);

    let created = fixture.create_in("Dev/CI", "npm").unwrap();
    let stored = fixture.store("Dev/CI/pypi#token", "minted").unwrap();
    let changed = fixture
        .store("Dev/GitHub#password", "new-password")
        .unwrap();

    assert_eq!(created.reference.path, "Dev/CI/npm");
    assert!(stored.created);
    assert!(!changed.created);
    assert_eq!(changed.reference.uuid, fixture.github.to_hex());
    assert_eq!(fixture.titles_in(fixture.ci), ["npm", "pypi"]);
    assert_eq!(fixture.password_of(fixture.github), "new-password");
    assert!(fixture.approver.prompts().is_empty());
    let decided: Vec<(AuditAction, AuditOutcome, Option<DecidingRule>)> = fixture
        .records()
        .iter()
        .map(|record| (record.action, record.outcome, record.decided_by))
        .collect();
    assert_eq!(
        decided,
        [
            (
                AuditAction::Create,
                AuditOutcome::Allowed,
                Some(DecidingRule::StandingApproval)
            ),
            (
                AuditAction::Store,
                AuditOutcome::Allowed,
                Some(DecidingRule::StandingApproval)
            ),
            (
                AuditAction::Store,
                AuditOutcome::Allowed,
                Some(DecidingRule::StandingApproval)
            ),
        ]
    );
}

#[test]
fn a_change_keeps_the_previous_version_in_history_and_changes_only_the_field_asked_for() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let dev_before = fixture.titles_in(fixture.dev);

    fixture
        .store("Dev/GitHub#password", "new-password")
        .unwrap();

    let entry = fixture.entry(fixture.github);
    assert_eq!(entry.password().expose_secret(), "new-password");
    assert_eq!(entry.title(), "GitHub");
    assert_eq!(entry.username(), "octocat");
    assert_eq!(entry.url(), "https://github.com");
    assert_eq!(entry.notes(), "rotate yearly");
    assert_eq!(entry.tags(), ["work"]);
    assert_eq!(entry.custom_fields().len(), 1);
    assert_eq!(entry.custom_fields()[0].name, "Account");
    assert_eq!(entry.attachments().len(), 1);
    assert_eq!(entry.attachments()[0].name, "key.pem");
    let history: Vec<String> = entry
        .history()
        .iter()
        .map(|old| old.password().expose_secret().to_owned())
        .collect();
    assert_eq!(history, ["old-password"]);
    // Still in its Group, which keeps its name and every Entry it had.
    assert_eq!(fixture.titles_in(fixture.dev), dev_before);
    assert_eq!(
        fixture
            .workspace()
            .group(fixture.vault, fixture.dev)
            .unwrap()
            .name(),
        "Dev"
    );
}

#[test]
fn a_gateway_with_the_switch_creates_and_changes_logins_in_its_scope_keeping_history() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();

    let created = fixture
        .create_login(serde_json::json!({
            "title": "npm", "password": "npm-value", "website": "https://npmjs.com",
            "group": "Dev/CI",
        }))
        .unwrap();
    fixture
        .update_login(
            fixture.github,
            serde_json::json!({ "password": "new-password" }),
        )
        .unwrap();

    assert!(!created.is_empty());
    assert_eq!(fixture.titles_in(fixture.ci), ["npm"]);
    let github = fixture.entry(fixture.github);
    assert_eq!(github.password().expose_secret(), "new-password");
    assert_eq!(github.username(), "octocat");
    assert_eq!(github.notes(), "rotate yearly");
    assert_eq!(github.attachments().len(), 1);
    assert_eq!(github.history().len(), 1);
    assert_eq!(
        github.history()[0].password().expose_secret(),
        "old-password"
    );
    let whoami = fixture.gateway.whoami(&*fixture.shared).unwrap();
    assert!(whoami.can_write_in_scope);
    // Every Group a gateway is given carries its Standing approval, which decides its writes.
    let decided: Vec<Option<DecidingRule>> = fixture
        .records()
        .iter()
        .filter(|record| record.outcome == AuditOutcome::Allowed)
        .map(|record| record.decided_by)
        .collect();
    assert_eq!(decided, [Some(DecidingRule::StandingApproval); 2]);
}

#[test]
fn the_switch_without_the_create_right_writes_nothing() {
    let fixture = Fixture::new();
    fixture.write_in_scope(&AgentSessionOrGateway::Agent(fixture.codex.clone()), true);
    let before = fixture.snapshot();

    assert_eq!(
        fixture.store_as(&fixture.codex, "Dev/GitHub#password", "new"),
        Err(AgentError::NoCreateRight)
    );
    assert_eq!(
        fixture.create_as(&fixture.codex, Some("Dev"), "npm"),
        Err(AgentError::NoCreateRight)
    );
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_read_only_gateway_is_told_apart_from_one_that_may_not_write_that_entry() {
    let fixture = Fixture::new();
    let gateway = AgentSessionOrGateway::Gateway(fixture.gateway.clone());
    fixture.write_in_scope(&gateway, true);
    let pairing = fixture.gateway.pairing().clone();
    fixture
        .workspace()
        .set_agent_pairing_access(fixture.vault, &pairing, vec![fixture.dev], false)
        .unwrap();

    let read_only = fixture.update_login(fixture.github, serde_json::json!({ "password": "x" }));
    let whoami = fixture.gateway.whoami(&*fixture.shared).unwrap();

    assert_eq!(read_only, Err(GatewayError::ReadOnly));
    assert!(!whoami.can_write);
    assert!(!whoami.can_write_in_scope);
}

// Decided like a use.

#[test]
fn without_a_standing_approval_a_write_asks_and_its_prompt_names_the_write_but_no_value() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approver.answer(allow());
    fixture.approver.answer(allow());

    fixture
        .store("Dev/GitHub#password", "new-password-value")
        .unwrap();
    fixture.create_in("Dev/CI", "npm").unwrap();

    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 2);
    let change = &prompts[0];
    assert_eq!(change.pairing, "claude");
    assert_eq!(change.entry_title, "GitHub");
    assert_eq!(change.entry_uuid, fixture.github.to_hex());
    assert_eq!(change.reference, "Dev/GitHub");
    assert!(!change.can_remember);
    assert!(!change.always_ask);
    let write = change.write.as_ref().unwrap();
    assert_eq!(write.action, AuditAction::Store);
    assert_eq!(write.fields, ["password"]);
    assert_eq!(write.new_in, None);
    let create = &prompts[1];
    assert_eq!(create.entry_title, "npm");
    assert_eq!(create.entry_uuid, "");
    assert_eq!(create.reference, "Dev/CI/npm");
    let write = create.write.as_ref().unwrap();
    assert_eq!(write.action, AuditAction::Create);
    assert_eq!(write.new_in.as_deref(), Some("Dev/CI"));
    for prompt in &prompts {
        let json = serde_json::to_string(prompt).unwrap();
        assert!(!json.contains("new-password-value"), "{json}");
        assert!(!json.contains("old-password"), "{json}");
    }
    // Each answer is logged once, as the write it allowed, by the prompt.
    let records = fixture.records();
    assert_eq!(records.len(), 2);
    for record in &records {
        assert_eq!(record.outcome, AuditOutcome::Allowed);
        assert_eq!(record.decided_by, Some(DecidingRule::Prompt));
        assert_eq!(record.reason.as_deref(), Some("allowed once at a prompt"));
    }
    assert_eq!(fixture.password_of(fixture.github), "new-password-value");
    assert_eq!(fixture.titles_in(fixture.ci), ["npm"]);
}

#[test]
fn a_write_the_user_denies_or_doesnt_answer_or_cant_be_asked_about_writes_nothing() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let before = fixture.snapshot();
    fixture.approver.answer(Approval::Deny { remember: true });
    fixture.approver.answer(Approval::Unanswered);

    let denied = fixture.store("Dev/GitHub#password", "x");
    let unanswered = fixture.create_in("Dev/CI", "npm");
    // Nothing left to answer: no Approver online, so it is refused at once.
    let unasked = fixture.store("Dev/GitHub#password", "x");

    assert_eq!(
        denied,
        Err(AgentError::WriteDenied("Dev/GitHub".to_owned()))
    );
    assert_eq!(
        unanswered,
        Err(AgentError::WriteUnanswered("Dev/CI/npm".to_owned()))
    );
    assert_eq!(
        unasked,
        Err(AgentError::WriteNeedsApprover {
            reference: "Dev/GitHub".to_owned(),
            always_ask: false,
        })
    );
    assert_eq!(fixture.snapshot(), before);
    let reasons: Vec<(Option<String>, Option<DecidingRule>)> = fixture
        .records()
        .iter()
        .map(|record| {
            assert_eq!(record.outcome, AuditOutcome::Denied);
            (record.reason.clone(), record.decided_by)
        })
        .collect();
    assert_eq!(
        reasons,
        [
            (
                Some("denied once at a prompt".to_owned()),
                Some(DecidingRule::Prompt)
            ),
            (
                Some("nobody answered the prompt in time".to_owned()),
                Some(DecidingRule::Prompt)
            ),
            (
                Some("no Approver to ask".to_owned()),
                Some(DecidingRule::Prompt)
            ),
        ]
    );
}

#[test]
fn under_a_default_agent_policy_of_deny_a_write_no_standing_approval_covers_is_refused_unasked() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture
        .workspace()
        .set_default_agent_policy(fixture.vault, DefaultAgentPolicy::Deny)
        .unwrap();
    let before = fixture.snapshot();

    assert_eq!(
        fixture.store("Dev/GitHub#password", "x"),
        Err(AgentError::WriteDenied("Dev/GitHub".to_owned()))
    );
    assert_eq!(
        fixture.create_in("Dev", "npm"),
        Err(AgentError::WriteDenied("Dev/npm".to_owned()))
    );
    // The own subgroup still takes writes: the create right is the user's say-so there.
    fixture.create_as(&fixture.claude, None, "Fly.io").unwrap();

    assert!(fixture.approver.prompts().is_empty());
    let after: Vec<String> = fixture.snapshot();
    assert_eq!(after.len(), before.len() + 1);
    let decided: Vec<Option<DecidingRule>> = fixture
        .records()
        .iter()
        .map(|record| record.decided_by)
        .collect();
    assert_eq!(
        decided,
        [
            Some(DecidingRule::DefaultAgentPolicy),
            Some(DecidingRule::DefaultAgentPolicy),
            None
        ]
    );
}

#[test]
fn a_remembered_agent_access_decision_neither_refuses_nor_allows_a_write() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let pairing = fixture.claude.pairing().clone();
    let gh = AgentUse::Program("gh".to_owned());
    {
        let mut workspace = fixture.workspace();
        workspace
            .remember_agent_decision(
                fixture.vault,
                fixture.github,
                &pairing,
                &gh,
                AgentDecision::Allow,
            )
            .unwrap();
    }

    // A remembered allow for `gh` doesn't let a write through unasked.
    let unasked = fixture.store("Dev/GitHub#password", "x");
    assert_eq!(
        unasked,
        Err(AgentError::WriteNeedsApprover {
            reference: "Dev/GitHub".to_owned(),
            always_ask: false,
        })
    );

    // And a remembered deny for `gh` doesn't stop one a Standing approval covers.
    fixture
        .workspace()
        .remember_agent_decision(
            fixture.vault,
            fixture.github,
            &pairing,
            &gh,
            AgentDecision::Deny,
        )
        .unwrap();
    fixture.approve(&pairing, fixture.dev);
    fixture.store("Dev/GitHub#password", "approved").unwrap();

    assert_eq!(fixture.password_of(fixture.github), "approved");
    assert_eq!(
        fixture.last_record().decided_by,
        Some(DecidingRule::StandingApproval)
    );
}

#[test]
fn an_always_ask_entry_is_asked_about_under_a_standing_approval_and_in_the_own_subgroup() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let own_entry = fixture
        .store("Agents/claude/Fly.io#token", "first")
        .unwrap();
    let own_entry = EntryId::from_hex(&own_entry.reference.uuid).unwrap();
    {
        let mut workspace = fixture.workspace();
        workspace
            .set_always_ask(fixture.vault, fixture.github, true)
            .unwrap();
        workspace
            .set_always_ask(fixture.vault, own_entry, true)
            .unwrap();
    }
    fixture.approver.answer(allow());

    fixture.store("Dev/GitHub#password", "asked").unwrap();
    let own = fixture.store("Agents/claude/Fly.io#token", "second");

    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .all(|prompt| prompt.always_ask && !prompt.can_remember)
    );
    assert_eq!(fixture.password_of(fixture.github), "asked");
    assert_eq!(
        own,
        Err(AgentError::WriteNeedsApprover {
            reference: "Agents/claude/Fly.io".to_owned(),
            always_ask: true,
        })
    );
    let records = fixture.records();
    let last_two: Vec<(AuditOutcome, Option<DecidingRule>)> = records[records.len() - 2..]
        .iter()
        .map(|record| (record.outcome, record.decided_by))
        .collect();
    assert_eq!(
        last_two,
        [
            (AuditOutcome::Allowed, Some(DecidingRule::AlwaysAsk)),
            (AuditOutcome::Denied, Some(DecidingRule::AlwaysAsk)),
        ]
    );
}

#[test]
fn a_gateways_write_to_an_always_ask_entry_is_refused_and_writes_nothing_until_it_can_be_asked() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();
    fixture
        .workspace()
        .set_always_ask(fixture.vault, fixture.github, true)
        .unwrap();
    let before = fixture.snapshot();

    let refused = fixture.update_login(fixture.github, serde_json::json!({ "password": "x" }));

    assert_eq!(refused, Err(GatewayError::NotWritable));
    assert_eq!(fixture.snapshot(), before);
    let record = fixture.last_record();
    assert_eq!(record.outcome, AuditOutcome::Denied);
    assert_eq!(record.decided_by, Some(DecidingRule::AlwaysAsk));
}

#[test]
fn an_always_ask_entry_in_the_own_subgroup_is_asked_about_with_the_switch_off_too() {
    let fixture = Fixture::new();
    let own = fixture
        .store("Agents/claude/Fly.io#token", "first")
        .unwrap();
    let own = EntryId::from_hex(&own.reference.uuid).unwrap();
    let login = fixture
        .create_login(serde_json::json!({ "title": "Shop", "password": "first" }))
        .unwrap();
    let login = EntryId::from_hex(&login.replace('-', "")).unwrap();
    {
        let mut workspace = fixture.workspace();
        workspace.set_always_ask(fixture.vault, own, true).unwrap();
        workspace
            .set_always_ask(fixture.vault, login, true)
            .unwrap();
    }
    fixture.approver.answer(allow());

    fixture
        .store("Agents/claude/Fly.io#token", "asked")
        .unwrap();
    let refused = fixture.update_login(login, serde_json::json!({ "password": "x" }));

    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].always_ask && !prompts[0].can_remember);
    assert_eq!(
        fixture.records()[fixture.records().len() - 2].decided_by,
        Some(DecidingRule::AlwaysAsk)
    );
    assert_eq!(refused, Err(GatewayError::NotWritable));
    assert_eq!(fixture.password_of(login), "first");
    assert_eq!(
        fixture.last_record().decided_by,
        Some(DecidingRule::AlwaysAsk)
    );
}

// Never Hidden from Agents, the Recycle Bin or outside the scope.

#[test]
fn hidden_recycled_and_out_of_scope_entries_answer_a_store_as_entries_that_dont_exist() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let recycled = {
        let mut workspace = fixture.workspace();
        let id = workspace
            .create_entry(fixture.vault, fixture.dev, &EntryFields::default())
            .unwrap();
        workspace.delete_entry(fixture.vault, id).unwrap();
        id
    };
    let before = fixture.snapshot();
    let unknown = |name: &str| {
        let reference = format!("{name}#password");
        Err(AgentError::UnknownReference(reference))
    };

    for entry in [fixture.bank, fixture.deploy_key, fixture.mail, recycled] {
        let name = entry.to_hex();
        assert_eq!(
            fixture.store(&format!("{name}#password"), "overwritten"),
            unknown(&name)
        );
    }
    let nowhere = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        fixture.store(&format!("{nowhere}#password"), "x"),
        unknown(nowhere)
    );
    // By path, in a Group it doesn't reach: as a Group that doesn't exist.
    for name in ["Dev/Private/deploy key", "Personal/Mail", "Nowhere/Mail"] {
        assert_eq!(
            fixture.store(&format!("{name}#password"), "x"),
            unknown(name)
        );
    }

    assert_eq!(fixture.snapshot(), before);
    assert!(fixture.approver.prompts().is_empty());
    assert!(
        fixture
            .records()
            .iter()
            .all(|record| record.entry.is_none() || record.outcome == AuditOutcome::Denied)
    );
}

#[test]
fn a_store_to_a_hidden_entrys_path_leaves_it_alone_as_if_it_didnt_exist() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);

    // `Dev/Bank` names no Entry the pairing reads, so a store there creates one, as it would if
    // the hidden one didn't exist; the hidden one keeps its password and has no history.
    let written = fixture.store("Dev/Bank#password", "new").unwrap();

    assert!(written.created);
    assert_ne!(written.reference.uuid, fixture.bank.to_hex());
    assert_eq!(fixture.password_of(fixture.bank), "Bank-value");
    assert!(fixture.entry(fixture.bank).history().is_empty());
}

#[test]
fn hidden_recycled_and_out_of_scope_groups_answer_a_create_as_groups_that_dont_exist() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let recycled = {
        let mut workspace = fixture.workspace();
        let id = workspace
            .create_group(fixture.vault, fixture.dev, "Old")
            .unwrap();
        workspace.delete_group(fixture.vault, id).unwrap();
        id
    };
    let before = fixture.snapshot();
    let (private, personal, recycled) = (
        fixture.private.to_hex(),
        fixture.personal.to_hex(),
        recycled.to_hex(),
    );

    for group in [
        "Dev/Private",
        private.as_str(),
        "Personal",
        personal.as_str(),
        recycled.as_str(),
        "Dev/Old",
        "0123456789abcdef0123456789abcdef",
        "Nowhere",
    ] {
        assert_eq!(
            fixture.create_in(group, "npm"),
            Err(AgentError::UnknownGroup(group.to_owned())),
            "{group}"
        );
    }
    assert_eq!(fixture.snapshot(), before);
    assert!(fixture.approver.prompts().is_empty());
}

#[test]
fn a_gateway_is_told_of_a_hidden_or_out_of_scope_group_or_login_as_of_none() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();
    let before = fixture.snapshot();

    for group in [
        "Dev/Private".to_owned(),
        fixture.private.to_hex(),
        "Personal".to_owned(),
        "Nowhere".to_owned(),
    ] {
        assert_eq!(
            fixture.create_login(serde_json::json!({
                "title": "npm", "password": "p", "group": group,
            })),
            Err(GatewayError::NoSuchGroup),
            "{group}"
        );
    }
    for entry in [fixture.bank, fixture.deploy_key, fixture.mail] {
        assert_eq!(
            fixture.update_login(entry, serde_json::json!({ "password": "x" })),
            Err(GatewayError::NotFound)
        );
    }

    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn create_entry_cant_leave_its_scope_by_any_path_form() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let before = fixture.snapshot();

    for group in [
        "..",
        "Dev/..",
        "Dev/../Personal",
        "../Personal",
        "/Personal",
        "/Dev",
        "Dev/",
        "Dev//CI",
        "/",
        " Dev",
        "Agents",
        "Agents/codex",
    ] {
        assert_eq!(
            fixture.create_in(group, "npm"),
            Err(AgentError::UnknownGroup(group.to_owned())),
            "{group}"
        );
    }
    for title in ["Personal/npm", "../npm", "a/b"] {
        assert!(
            matches!(
                fixture.create_in("Dev", title),
                Err(AgentError::BadEntry(_))
            ),
            "{title}"
        );
    }
    for reference in [
        "../Personal/x#token",
        "/Personal/x#token",
        "Dev/../Personal/x#token",
        "Dev/Missing/x#token",
    ] {
        assert_eq!(
            fixture.store(reference, "x"),
            Err(AgentError::UnknownReference(reference.to_owned())),
            "{reference}"
        );
    }

    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_group_or_new_entry_path_that_two_groups_share_is_refused_rather_than_guessed() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let twin = fixture
        .workspace()
        .create_group(fixture.vault, fixture.dev, "CI")
        .unwrap();

    assert_eq!(
        fixture.create_in("Dev/CI", "npm"),
        Err(AgentError::AmbiguousGroup("Dev/CI".to_owned()))
    );
    assert_eq!(
        fixture.store("Dev/CI/npm#token", "x"),
        Err(AgentError::AmbiguousReference(
            "Dev/CI/npm#token".to_owned()
        ))
    );
    // Its UUID is never ambiguous.
    fixture.create_in(&twin.to_hex(), "npm").unwrap();
    assert_eq!(fixture.titles_in(twin), ["npm"]);
    assert!(fixture.titles_in(fixture.ci).is_empty());
}

#[test]
fn create_entry_wont_overwrite_an_entry_of_the_same_title_in_its_group() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let before = fixture.snapshot();

    assert_eq!(
        fixture.create_in("Dev", "GitHub"),
        Err(AgentError::EntryExists("Dev/GitHub".to_owned()))
    );
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn the_root_group_takes_writes_only_for_a_pairing_given_the_whole_vault() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let root = {
        let workspace = fixture.workspace();
        workspace
            .readable_vault(fixture.vault)
            .unwrap()
            .vault()
            .root()
            .id()
    };
    assert_eq!(
        fixture.create_in("/", "npm"),
        Err(AgentError::UnknownGroup("/".to_owned()))
    );

    let pairing = fixture.claude.pairing().clone();
    fixture
        .workspace()
        .set_agent_pairing_access(fixture.vault, &pairing, vec![root], true)
        .unwrap();
    fixture.approve(&pairing, root);
    let created = fixture.create_in("/", "npm").unwrap();
    let stored = fixture.store("pypi#token", "minted").unwrap();

    assert_eq!(created.reference.path, "npm");
    assert_eq!(stored.reference.path, "pypi");
    // Still nothing Hidden from Agents, and nothing in the Recycle Bin.
    assert_eq!(
        fixture.create_in("Dev/Private", "npm"),
        Err(AgentError::UnknownGroup("Dev/Private".to_owned()))
    );
}

// While the user is asked.

#[test]
fn a_switch_turned_off_while_the_user_is_asked_writes_nothing() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let (shared, vault, pairing) = (
        fixture.shared.clone(),
        fixture.vault,
        fixture.claude.pairing().clone(),
    );
    fixture.approver.while_asked(move || {
        shared
            .workspace()
            .set_may_write_in_scope(vault, &pairing, false)
            .unwrap();
    });
    fixture.approver.answer(allow());
    let before = fixture.snapshot();

    let refused = fixture.store("Dev/GitHub#password", "x");

    assert_eq!(
        refused,
        Err(AgentError::NotOwnEntry("Dev/GitHub#password".to_owned()))
    );
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(fixture.last_record().outcome, AuditOutcome::Denied);
}

#[test]
fn a_create_right_taken_away_while_the_user_is_asked_writes_nothing() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let (shared, vault, pairing, dev) = (
        fixture.shared.clone(),
        fixture.vault,
        fixture.claude.pairing().clone(),
        fixture.dev,
    );
    fixture.approver.while_asked(move || {
        shared
            .workspace()
            .set_agent_pairing_access(vault, &pairing, vec![dev], false)
            .unwrap();
    });
    fixture.approver.answer(allow());
    let before = fixture.snapshot();

    assert_eq!(
        fixture.create_in("Dev/CI", "npm"),
        Err(AgentError::NoCreateRight)
    );
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_lock_while_the_user_is_asked_writes_nothing_and_the_log_says_so() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let (shared, vault) = (fixture.shared.clone(), fixture.vault);
    fixture.approver.while_asked(move || lock(&shared, vault));
    fixture.approver.answer(allow());

    let refused = fixture.store("Dev/GitHub#password", "x");

    assert_eq!(refused, Err(AgentError::Locked));
    let record = fixture.last_record();
    assert_eq!(record.outcome, AuditOutcome::Denied);
    assert_eq!(record.decided_by, Some(DecidingRule::Prompt));
    assert_eq!(
        record.reason.as_deref(),
        Some("allowed once at a prompt, but keefast was locked before it was written")
    );
}

#[test]
fn a_revoke_while_the_user_is_asked_writes_nothing() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let (shared, vault, pairing) = (
        fixture.shared.clone(),
        fixture.vault,
        fixture.claude.pairing().clone(),
    );
    fixture.approver.while_asked(move || {
        shared
            .workspace()
            .revoke_agent_pairing(vault, &pairing)
            .unwrap();
    });
    fixture.approver.answer(allow());
    let before = fixture.snapshot();

    let refused = fixture.create_in("Dev/CI", "npm");

    assert_eq!(refused, Err(AgentError::NotPaired));
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(
        fixture.last_record().reason.as_deref(),
        Some("allowed once at a prompt, but the pairing was revoked before it was written")
    );
}

#[test]
fn an_entry_made_at_the_path_while_the_user_is_asked_is_not_overwritten_unasked() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let (shared, vault, ci) = (fixture.shared.clone(), fixture.vault, fixture.ci);
    fixture.approver.while_asked(move || {
        let fields = EntryFields {
            title: "npm".to_owned(),
            password: SecretString::from("someone-elses".to_owned()),
            ..EntryFields::default()
        };
        shared.workspace().create_entry(vault, ci, &fields).unwrap();
    });
    fixture.approver.answer(allow());

    // The user allowed a new Entry; meanwhile one appeared at that path, which would be changed.
    let refused = fixture.store("Dev/CI/npm#password", "mine");

    assert_eq!(
        refused,
        Err(AgentError::ChangedWhileAsked("Dev/CI/npm".to_owned()))
    );
    let workspace = fixture.workspace();
    let npm = &workspace.group(vault, ci).unwrap().entries()[0];
    assert_eq!(npm.password().expose_secret(), "someone-elses");
}

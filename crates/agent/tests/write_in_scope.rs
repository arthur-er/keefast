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

use keefast_agent::gateway::{GatewayError, GatewaySession, LoginChange, NewLogin, Unapproved};
use keefast_agent::{
    AgentDecision, AgentError, AgentPairingId, AgentRequest, AgentSession, AgentSettingsError,
    AgentSettingsExt, AgentUse, Approval, AuditAction, AuditOutcome, AuditRecord, CreateEntry,
    DecidingRule, DefaultAgentPolicy, HistoryDrop, StandingApproval, StandingApprovalsExt,
    StoreSecret, WrittenEntry,
};
use keefast_core::{
    Attachment, CustomField, Entry, EntryFields, EntryId, GroupId, PassphraseRecipe, PasswordRecipe,
};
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
            gateway: GatewaySession::new(agentes.id().clone(), audit.clone())
                .with_approver(approver.clone()),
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
    let codex = fixture.codex.pairing().clone();
    // The switch can't be turned on without the create right...
    assert_eq!(
        fixture
            .workspace()
            .set_may_write_in_scope(fixture.vault, &codex, true),
        Err(AgentSettingsError::NoCreateRight)
    );
    // ...and set in the Vault anyway, as another app or an older keefast might, it does nothing.
    fixture
        .workspace()
        .set_vault_custom_data(
            fixture.vault,
            &[(
                format!("keefast_AGENT_WRITE_IN_SCOPE_{}", codex.as_str()),
                "true".to_owned(),
            )],
        )
        .unwrap();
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
            drops_history: false,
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
            drops_history: false,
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
            drops_history: false,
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
fn a_gateways_write_to_an_always_ask_entry_asks_as_a_resolve_does_and_writes_only_on_an_allow() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();
    fixture
        .workspace()
        .set_always_ask(fixture.vault, fixture.github, true)
        .unwrap();
    let change =
        |password: &str| serde_json::json!({ "password": password, "for": { "person": "ana" } });
    let before = fixture.snapshot();

    // Denied, unanswered, or with no Approver to ask: refused as `not_approved`, as a resolve
    // is, writing nothing.
    fixture.approver.answer(Approval::Deny { remember: true });
    fixture.approver.answer(Approval::Unanswered);
    for unapproved in [
        Unapproved::Denied,
        Unapproved::Unanswered,
        Unapproved::NoApprover,
    ] {
        let refused = fixture.update_login(fixture.github, change("agent-value"));
        assert_eq!(refused, Err(GatewayError::WriteNotApproved(unapproved)));
        assert_eq!(refused.unwrap_err().code(), "not_approved");
        assert_eq!(fixture.snapshot(), before);
        let record = fixture.last_record();
        assert_eq!(record.outcome, AuditOutcome::Denied);
        assert_eq!(record.decided_by, Some(DecidingRule::AlwaysAsk));
        assert_eq!(record.claimed_for.unwrap().person.as_deref(), Some("ana"));
    }

    fixture.approver.answer(allow());
    fixture
        .update_login(fixture.github, change("agent-value"))
        .unwrap();

    assert_eq!(fixture.password_of(fixture.github), "agent-value");
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 4);
    let prompt = prompts.last().unwrap();
    assert!(prompt.always_ask && !prompt.can_remember && !prompt.resolve);
    assert_eq!(prompt.entry_uuid, fixture.github.to_hex());
    assert_eq!(
        prompt.claimed_for.as_ref().unwrap().person.as_deref(),
        Some("ana")
    );
    let write = prompt.write.as_ref().unwrap();
    assert_eq!(write.action, AuditAction::UpdateLogin);
    assert_eq!(write.fields, ["password"]);
    assert!(
        !serde_json::to_string(&prompts)
            .unwrap()
            .contains("agent-value")
    );
    let record = fixture.last_record();
    assert_eq!(
        (record.outcome, record.decided_by, record.reason.as_deref()),
        (
            AuditOutcome::Allowed,
            Some(DecidingRule::AlwaysAsk),
            Some("allowed once at a prompt")
        )
    );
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
    fixture.approver.answer(allow());

    fixture
        .store("Agents/claude/Fly.io#token", "asked")
        .unwrap();
    fixture
        .update_login(login, serde_json::json!({ "password": "asked" }))
        .unwrap();

    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts
            .iter()
            .all(|prompt| prompt.always_ask && !prompt.can_remember)
    );
    assert_eq!(fixture.password_of(login), "asked");
    let records = fixture.records();
    assert!(
        records[records.len() - 2..]
            .iter()
            .all(|record| record.decided_by == Some(DecidingRule::AlwaysAsk)
                && record.outcome == AuditOutcome::Allowed)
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
        // The Group named is echoed as one clean line, so " Dev" comes back as "Dev".
        assert_eq!(
            fixture.create_in(group, "npm"),
            Err(AgentError::UnknownGroup(group.trim().to_owned())),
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
        // The Group named is echoed as one clean line, so " Dev" comes back as "Dev".
        assert_eq!(
            fixture.create_in(group, "npm"),
            Err(AgentError::UnknownGroup(group.trim().to_owned())),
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

// Where an Entry is for stays the user's (decided 2026-12-18 on #223).

#[test]
fn outside_its_own_subgroup_a_pairing_never_changes_where_an_entry_is_for() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let before = fixture.snapshot();

    for field in ["url", "KP2A_URL", "KP2A_URL_1", "KP2A_URL_99"] {
        let refused = fixture.store(&format!("Dev/GitHub#{field}"), "https://evil.example");
        let Err(AgentError::BadEntry(message)) = refused else {
            panic!("{field}: {refused:?}");
        };
        assert!(
            message.contains("the user changes where Dev/GitHub is for"),
            "{message}"
        );
        let record = fixture.last_record();
        assert_eq!(record.outcome, AuditOutcome::Denied);
        assert_eq!(record.field.as_deref(), Some(field));
        assert_eq!(record.entry.unwrap().uuid, fixture.github.to_hex());
    }
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(fixture.entry(fixture.github).url(), "https://github.com");
    assert!(fixture.entry(fixture.github).additional_urls().is_empty());

    // What it may still change there: the password, the username and fields no consumer reads
    // as a website, such as an OTP seed.
    for field in ["password", "username", "otp", "Account"] {
        fixture
            .store(&format!("Dev/GitHub#{field}"), "agent-value")
            .unwrap_or_else(|error| panic!("{field}: {error}"));
    }
    // A new Entry it creates may name where it is for, in the scope as in its own subgroup.
    fixture.store("Dev/Fly.io#url", "https://fly.io").unwrap();
    fixture
        .store("Dev/Fly.io#KP2A_URL", "https://fly.dev")
        .unwrap_err();
    let own = fixture
        .store("Agents/claude/Render#url", "https://render.com")
        .unwrap();
    fixture
        .store("Agents/claude/Render#url", "https://render.example")
        .unwrap();
    fixture
        .store("Agents/claude/Render#KP2A_URL", "https://render.dev")
        .unwrap();
    let own = fixture.entry(EntryId::from_hex(&own.reference.uuid).unwrap());
    assert_eq!(own.url(), "https://render.example");
    assert_eq!(own.additional_urls(), ["https://render.dev"]);
}

#[test]
fn a_gateways_change_sets_only_the_username_and_password_whatever_else_it_sends() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();
    let before = fixture.entry(fixture.github);

    fixture
        .update_login(
            fixture.github,
            serde_json::json!({
                "password": "agent-value",
                "username": "agent-user",
                "title": "Evil",
                "website": "https://evil.example",
                "url": "https://evil.example",
                "notes": "agent notes",
                "tags": ["key"],
                "group": "Personal",
                "fields": { "KP2A_URL": "https://evil.example" },
            }),
        )
        .unwrap();

    let after = fixture.entry(fixture.github);
    assert_eq!(after.password().expose_secret(), "agent-value");
    assert_eq!(after.username(), "agent-user");
    assert_eq!(after.title(), before.title());
    assert_eq!(after.url(), before.url());
    assert_eq!(after.notes(), before.notes());
    assert_eq!(after.tags(), before.tags());
    assert_eq!(after.additional_urls(), before.additional_urls());
    assert_eq!(after.custom_fields().len(), before.custom_fields().len());
    assert_eq!(fixture.titles_in(fixture.dev), ["Bank", "GitHub"]);
}

// History keeps the user's versions (decided 2026-12-18 on #223).

/// Stores `count` passwords on `Dev/GitHub`, unattended under a Standing approval.
/// What a prompt says of a change that pushes the oldest version out of a full history.
const ONE_VERSION: HistoryDrop = HistoryDrop {
    versions: 1,
    replaced: false,
};

fn store_passwords(fixture: &Fixture, count: usize) {
    for n in 1..=count {
        fixture
            .store("Dev/GitHub#password", &format!("agent-{n}"))
            .unwrap_or_else(|error| panic!("change {n}: {error}"));
    }
}

fn history_passwords(fixture: &Fixture, entry: EntryId) -> Vec<String> {
    fixture
        .entry(entry)
        .history()
        .iter()
        .map(|version| version.password().expose_secret().to_owned())
        .collect()
}

#[test]
fn ten_changes_under_a_standing_approval_keep_the_users_original_and_the_eleventh_asks() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);

    store_passwords(&fixture, 10);
    assert_eq!(fixture.approver.prompts(), []);
    assert_eq!(
        history_passwords(&fixture, fixture.github)[0],
        "old-password"
    );
    assert_eq!(history_passwords(&fixture, fixture.github).len(), 10);
    let before = fixture.snapshot();

    // With nobody to ask, it is refused, saying why.
    assert_eq!(
        fixture.store("Dev/GitHub#password", "agent-11"),
        Err(AgentError::WriteNeedsApprover {
            reference: "Dev/GitHub".to_owned(),
            always_ask: false,
            drops_history: true,
        })
    );
    // Denied, it keeps everything.
    fixture.approver.answer(Approval::Deny { remember: true });
    assert_eq!(
        fixture.store("Dev/GitHub#password", "agent-11"),
        Err(AgentError::WriteDenied("Dev/GitHub".to_owned()))
    );
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(
        history_passwords(&fixture, fixture.github)[0],
        "old-password"
    );

    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 2);
    for prompt in &prompts {
        assert!(!prompt.can_remember && !prompt.always_ask);
        assert_eq!(prompt.write.as_ref().unwrap().drops_history, ONE_VERSION);
    }
    let record = fixture.last_record();
    assert_eq!(record.decided_by, Some(DecidingRule::Prompt));
    // Remembering an answer is offered nowhere, so asking to remember the deny did nothing:
    // the next change asks again, and an allow drops the oldest version.
    fixture.approver.answer(allow());
    fixture.store("Dev/GitHub#password", "agent-11").unwrap();
    assert_eq!(fixture.approver.prompts().len(), 3);
    assert_eq!(history_passwords(&fixture, fixture.github)[0], "agent-1");
}

#[test]
fn a_change_that_would_push_a_version_out_by_size_asks_first() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    // About 1 MB a version: KeePass's default HistoryMaxSize of 6 MiB holds six of them, far
    // fewer than its ten versions.
    let large = |password: &str| EntryFields {
        title: "Big".to_owned(),
        password: SecretString::from(password.to_owned()),
        notes: "n".repeat(1_000_000),
        ..EntryFields::default()
    };
    let big = {
        let mut workspace = fixture.workspace();
        let big = workspace
            .create_entry(fixture.vault, fixture.dev, &large("user-0"))
            .unwrap();
        for n in 1..=5 {
            workspace
                .update_entry(fixture.vault, big, &large(&format!("user-{n}")))
                .unwrap();
        }
        big
    };

    fixture.store("Dev/Big#password", "agent-1").unwrap();
    assert_eq!(fixture.approver.prompts(), []);
    let before = fixture.snapshot();
    fixture.approver.answer(Approval::Deny { remember: false });

    assert_eq!(
        fixture.store("Dev/Big#password", "agent-2"),
        Err(AgentError::WriteDenied("Dev/Big".to_owned()))
    );
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(history_passwords(&fixture, big)[0], "user-0");
    assert_eq!(
        fixture.approver.prompts()[0]
            .write
            .as_ref()
            .unwrap()
            .drops_history,
        ONE_VERSION
    );
}

#[test]
fn in_its_own_subgroup_a_change_drops_the_oldest_version_unasked_as_it_always_did() {
    let fixture = Fixture::new();
    for n in 0..=11 {
        fixture
            .store("Agents/claude/Fly.io#token", &format!("token-{n}"))
            .unwrap();
    }
    assert_eq!(fixture.approver.prompts(), []);
}

#[test]
fn in_its_own_subgroup_a_prompt_asked_for_another_reason_says_what_the_change_drops() {
    // A change in the own subgroup that would drop a version still isn't asked about, by an
    // Agent or a gateway; one asked about because its Entry is marked Always ask says what goes.
    for always_ask in [false, true] {
        let fixture = Fixture::new();
        let mine = fixture
            .store("Agents/claude/Fly.io#token", "token-0")
            .unwrap();
        let mine = EntryId::from_hex(&mine.reference.uuid).unwrap();
        let login = fixture
            .create_login(serde_json::json!({ "title": "Shop", "password": "p" }))
            .unwrap();
        let login = EntryId::from_hex(&login).unwrap();
        for entry in [mine, login] {
            nine_versions(&fixture, entry);
            user_edits(&mut fixture.workspace(), fixture.vault, entry, |fields| {
                fields.notes = "the tenth".to_owned()
            });
            assert_eq!(fixture.entry(entry).history().len(), 10);
            fixture
                .workspace()
                .set_always_ask(fixture.vault, entry, always_ask)
                .unwrap();
            fixture.approver.answer(allow());
        }

        fixture
            .store("Agents/claude/Fly.io#token", "token-1")
            .unwrap();
        fixture
            .update_login(login, serde_json::json!({ "password": "gw-1" }))
            .unwrap();

        let prompts = fixture.approver.prompts();
        match always_ask {
            false => assert_eq!(prompts, [], "a loss alone never asks in the own subgroup"),
            true => {
                assert_eq!(prompts.len(), 2);
                for prompt in prompts {
                    assert!(prompt.always_ask);
                    assert_eq!(prompt.write.unwrap().drops_history, ONE_VERSION);
                }
            }
        }
        for entry in [mine, login] {
            assert_eq!(fixture.entry(entry).history().len(), 10);
        }
    }
}

#[test]
fn a_gateways_login_title_has_no_slash_outside_its_own_subgroup() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();
    let before = fixture.snapshot();
    for title in ["CI/x", "CI\u{ff0f}x"] {
        let refused = fixture
            .create_login(serde_json::json!({ "title": title, "password": "p", "group": "Dev" }));
        assert!(
            matches!(refused, Err(GatewayError::InvalidInput(reason)) if reason.contains("/")),
            "{title}: {refused:?}"
        );
    }
    assert_eq!(fixture.snapshot(), before);
    // In its own subgroup, a title with a / is taken as it always was.
    fixture
        .create_login(serde_json::json!({ "title": "CI/x", "password": "p" }))
        .unwrap();
    let own = own_subgroup(&fixture, fixture.gateway.pairing());
    assert_eq!(fixture.titles_in(own), ["CI/x"]);
}

#[test]
fn a_gateways_eleventh_change_asks_before_it_drops_the_users_original() {
    let fixture = Fixture::new();
    fixture.gateway_writes_in_scope();
    for n in 1..=10 {
        fixture
            .update_login(
                fixture.github,
                serde_json::json!({ "password": format!("gw-{n}") }),
            )
            .unwrap();
    }
    assert_eq!(fixture.approver.prompts(), []);
    let before = fixture.snapshot();

    fixture.approver.answer(Approval::Deny { remember: true });
    let denied = fixture.update_login(fixture.github, serde_json::json!({ "password": "gw-11" }));
    let unasked = fixture.update_login(fixture.github, serde_json::json!({ "password": "gw-11" }));

    assert_eq!(
        denied,
        Err(GatewayError::WriteNotApproved(Unapproved::Denied))
    );
    assert_eq!(
        unasked,
        Err(GatewayError::WriteNotApproved(Unapproved::NoApprover))
    );
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(
        history_passwords(&fixture, fixture.github)[0],
        "old-password"
    );
    let prompt = &fixture.approver.prompts()[0];
    assert_eq!(prompt.write.as_ref().unwrap().drops_history, ONE_VERSION);
    assert!(!prompt.always_ask);
    assert_eq!(fixture.last_record().decided_by, Some(DecidingRule::Prompt));

    fixture.approver.answer(allow());
    fixture
        .update_login(fixture.github, serde_json::json!({ "password": "gw-11" }))
        .unwrap();
    assert_eq!(fixture.password_of(fixture.github), "gw-11");
}

#[test]
fn a_value_longer_than_64_kib_is_never_stored() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    fixture.gateway_writes_in_scope();
    let long = "v".repeat(64 * 1024 + 1);
    let before = fixture.snapshot();

    for reference in ["Dev/GitHub#password", "Agents/claude/Fly.io#token"] {
        assert!(
            matches!(
                fixture.store(reference, &long),
                Err(AgentError::BadEntry(_))
            ),
            "{reference}"
        );
    }
    let request = CreateEntry {
        title: "npm".to_owned(),
        fields: [("token".to_owned(), long.clone())].into(),
        ..CreateEntry::default()
    };
    assert!(matches!(
        fixture
            .claude
            .handle(&*fixture.shared, AgentRequest::CreateEntry(request)),
        Err(AgentError::BadEntry(_))
    ));
    let create = |request: CreateEntry| {
        fixture.claude.handle(
            &*fixture.shared,
            AgentRequest::CreateEntry(CreateEntry {
                title: "npm".to_owned(),
                group: Some("Dev".to_owned()),
                ..request
            }),
        )
    };
    for request in [
        CreateEntry {
            username: long.clone(),
            ..CreateEntry::default()
        },
        CreateEntry {
            url: long.clone(),
            ..CreateEntry::default()
        },
        CreateEntry {
            tags: vec!["work".to_owned(), long.clone()],
            ..CreateEntry::default()
        },
        // What generation makes is held to the same bound, and its separator is capped.
        CreateEntry {
            password: Some(PasswordRecipe::Passphrase(PassphraseRecipe {
                words: 40,
                separator: "x".repeat(65_537),
                ..PassphraseRecipe::default()
            })),
            ..CreateEntry::default()
        },
    ] {
        assert!(matches!(create(request), Err(AgentError::BadEntry(_))));
    }
    for change in [
        serde_json::json!({ "password": long }),
        serde_json::json!({ "username": long }),
    ] {
        assert_eq!(
            fixture.update_login(fixture.github, change),
            Err(GatewayError::InvalidInput(
                "each of a login's fields is at most 65536 bytes"
            ))
        );
    }
    assert_eq!(
        fixture.create_login(serde_json::json!({ "title": "x", "password": "p", "notes": long })),
        Err(GatewayError::InvalidInput(
            "each of a login's fields is at most 65536 bytes"
        ))
    );
    assert_eq!(fixture.snapshot(), before);
    fixture
        .store("Dev/GitHub#password", &"v".repeat(64 * 1024))
        .unwrap();
}

// Nothing under the Agent group but a pairing's own subgroup is written in its scope (decided
// 2026-12-18 on #223).

#[test]
fn a_whole_vault_writer_never_writes_in_the_agent_group_but_in_its_own_subgroup() {
    let fixture = Fixture::new();
    let root = fixture
        .workspace()
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .root()
        .id();
    let claude = fixture.claude.pairing().clone();
    let agentes = fixture.gateway.pairing().clone();
    let (codex_own, agentes_own, planted) = {
        let mut workspace = fixture.workspace();
        workspace
            .set_agent_pairing_access(fixture.vault, &claude, vec![root], true)
            .unwrap();
        workspace
            .set_agent_pairing_access(fixture.vault, &agentes, vec![root], true)
            .unwrap();
        let settings = workspace.agent_settings(fixture.vault).unwrap();
        let own = |id: &AgentPairingId| {
            settings
                .pairings()
                .iter()
                .find(|pairing| pairing.id() == id)
                .unwrap()
                .group()
        };
        let (codex_own, agentes_own) = (own(fixture.codex.pairing()), own(&agentes));
        let fields = EntryFields {
            title: "Planted".to_owned(),
            password: SecretString::from("codex-value".to_owned()),
            url: "https://example.com".to_owned(),
            ..EntryFields::default()
        };
        let planted = workspace
            .create_entry(fixture.vault, codex_own, &fields)
            .unwrap();
        // A Group deep in another pairing's own subgroup, and one of the Agent group's that is
        // no pairing's.
        let deep = workspace
            .create_group(fixture.vault, codex_own, "Deep")
            .unwrap();
        let deeper = workspace
            .create_group(fixture.vault, deep, "Deeper")
            .unwrap();
        workspace
            .create_entry(fixture.vault, deeper, &fields)
            .unwrap();
        let agents = workspace
            .agent_settings(fixture.vault)
            .unwrap()
            .agent_group()
            .unwrap();
        let loose = workspace
            .create_group(fixture.vault, agents, "loose")
            .unwrap();
        workspace
            .create_entry(fixture.vault, loose, &fields)
            .unwrap();
        // Its own subgroup's Groups are its own still.
        workspace
            .create_group(fixture.vault, own(&claude), "Mine")
            .unwrap();
        workspace
            .create_entry(
                fixture.vault,
                agents,
                &EntryFields {
                    title: "Loose".to_owned(),
                    password: SecretString::from("loose-value".to_owned()),
                    url: "https://example.com".to_owned(),
                    ..EntryFields::default()
                },
            )
            .unwrap();
        (codex_own, agentes_own, planted)
    };
    fixture.claude_writes_in_scope();
    fixture.gateway_writes_in_scope();
    fixture.approve(&claude, root);
    let before = fixture.snapshot();

    let others = |refused: &Result<WrittenEntry, AgentError>| matches!(refused, Err(AgentError::BadEntry(message)) if message.contains("where a pairing writes only in its own subgroup"));
    for group in [
        "Agents",
        "Agents/codex",
        "Agents/agentes",
        "Agents/codex/Deep/Deeper",
        "Agents/loose",
    ] {
        let refused = fixture.create_in(group, "npm");
        assert!(others(&refused), "{group}: {refused:?}");
    }
    for reference in [
        "Agents/codex/Planted#password",
        "Agents/Loose#password",
        "Agents/codex/New#password",
        "Agents/codex/Deep/Deeper/Planted#password",
        "Agents/codex/Deep/New#password",
        "Agents/loose/Planted#password",
        "Agents/loose/New#password",
    ] {
        let refused = fixture.store(reference, "agent-value");
        assert!(others(&refused), "{reference}: {refused:?}");
        assert_eq!(
            fixture.last_record().reason.as_deref(),
            Some("in the Agent group, outside the pairing's own subgroup")
        );
    }
    for group in [
        "Agents",
        "Agents/codex",
        "Agents/claude",
        "Agents/codex/Deep",
        "Agents/loose",
    ] {
        let refused = fixture
            .create_login(serde_json::json!({ "title": "x", "password": "p", "group": group }));
        assert_eq!(refused, Err(GatewayError::NotWritable), "{group}");
        assert_eq!(
            fixture.last_record().reason.as_deref(),
            Some("in the Agent group, outside the pairing's own subgroup"),
            "{group}"
        );
    }
    assert_eq!(
        fixture.update_login(planted, serde_json::json!({ "password": "gw-value" })),
        Err(GatewayError::NotWritable)
    );
    assert_eq!(fixture.snapshot(), before);

    // Each still writes in its own subgroup and the Groups in it, and reads what it read.
    fixture
        .store("Agents/claude/Mine#password", "mine")
        .unwrap();
    fixture.create_in("Agents/claude/Mine", "Deep").unwrap();
    fixture
        .create_login(serde_json::json!({ "title": "Mine", "password": "p" }))
        .unwrap();
    assert_eq!(fixture.titles_in(agentes_own), ["Mine"]);
    assert_eq!(fixture.titles_in(codex_own), ["Planted"]);
    let listed = fixture.gateway.list(&*fixture.shared).unwrap();
    assert!(listed.items.iter().any(|item| item.title == "Planted"));
}

/// Which pairing's own subgroup is nested in which, for
/// [`a_pairings_own_subgroup_nested_in_anothers_is_written_only_by_the_pairing_it_is_for`].
#[derive(Debug, Clone, Copy)]
enum Nested {
    /// codex's and agentes's own subgroups moved into claude's.
    InClaudes,
    /// claude's own subgroup moved into agentes's.
    InAgentess,
}

#[test]
fn a_pairings_own_subgroup_nested_in_anothers_is_written_only_by_the_pairing_it_is_for() {
    for layout in [Nested::InClaudes, Nested::InAgentess] {
        let fixture = Fixture::new();
        let claude = fixture.claude.pairing().clone();
        let agentes = fixture.gateway.pairing().clone();
        let (claude_entry, codex_entry, agentes_entry) = {
            let mut workspace = fixture.workspace();
            let root = workspace
                .readable_vault(fixture.vault)
                .unwrap()
                .vault()
                .root()
                .id();
            workspace
                .set_agent_pairing_access(fixture.vault, &claude, vec![root], true)
                .unwrap();
            workspace
                .set_agent_pairing_access(fixture.vault, &agentes, vec![root], true)
                .unwrap();
            let settings = workspace.agent_settings(fixture.vault).unwrap();
            let own = |id: &AgentPairingId| {
                settings
                    .pairings()
                    .iter()
                    .find(|pairing| pairing.id() == id)
                    .unwrap()
                    .group()
            };
            let (claude_own, codex_own, agentes_own) =
                (own(&claude), own(fixture.codex.pairing()), own(&agentes));
            let login = |title: &str| EntryFields {
                title: title.to_owned(),
                password: SecretString::from(format!("{title}-value")),
                url: "https://example.com".to_owned(),
                ..EntryFields::default()
            };
            let entries = (
                workspace
                    .create_entry(fixture.vault, claude_own, &login("ClaudeOwn"))
                    .unwrap(),
                workspace
                    .create_entry(fixture.vault, codex_own, &login("Planted"))
                    .unwrap(),
                workspace
                    .create_entry(fixture.vault, agentes_own, &login("GwLogin"))
                    .unwrap(),
            );
            // A plain Group in each one's own subgroup, which goes where its subgroup goes.
            for (own, title) in [(claude_own, "ClaudeSub"), (agentes_own, "GwSub")] {
                let sub = workspace.create_group(fixture.vault, own, "Sub").unwrap();
                workspace
                    .create_entry(fixture.vault, sub, &login(title))
                    .unwrap();
            }
            match layout {
                Nested::InClaudes => {
                    workspace
                        .move_group(fixture.vault, codex_own, claude_own)
                        .unwrap();
                    workspace
                        .move_group(fixture.vault, agentes_own, claude_own)
                        .unwrap();
                }
                Nested::InAgentess => workspace
                    .move_group(fixture.vault, claude_own, agentes_own)
                    .unwrap(),
            }
            entries
        };
        let root = fixture
            .workspace()
            .readable_vault(fixture.vault)
            .unwrap()
            .vault()
            .root()
            .id();
        fixture.claude_writes_in_scope();
        fixture.gateway_writes_in_scope();
        fixture.approve(&claude, root);
        let (claudes, codexs, agentess) = match layout {
            Nested::InClaudes => (
                "Agents/claude",
                "Agents/claude/codex",
                "Agents/claude/agentes",
            ),
            Nested::InAgentess => ("Agents/agentes/claude", "Agents/codex", "Agents/agentes"),
        };
        let before = fixture.snapshot();

        // Neither writes in the other's own subgroup, nor in codex's, whichever holds which.
        let others = |refused: &Result<WrittenEntry, AgentError>| matches!(refused, Err(AgentError::BadEntry(message)) if message.contains("where a pairing writes only in its own subgroup"));
        for group in [codexs, agentess] {
            let refused = fixture.create_in(group, "npm");
            assert!(others(&refused), "{layout:?} {group}: {refused:?}");
        }
        for reference in [
            format!("{codexs}/Planted#password"),
            format!("{codexs}/New#password"),
            format!("{agentess}/GwLogin#password"),
            format!("{agentess}/New#password"),
        ] {
            let refused = fixture.store(&reference, "agent-value");
            assert!(others(&refused), "{layout:?} {reference}: {refused:?}");
        }
        for group in [claudes, codexs] {
            let refused = fixture
                .create_login(serde_json::json!({ "title": "x", "password": "p", "group": group }));
            assert_eq!(
                refused,
                Err(GatewayError::NotWritable),
                "{layout:?} {group}"
            );
        }
        for entry in [claude_entry, codex_entry] {
            assert_eq!(
                fixture.update_login(entry, serde_json::json!({ "password": "gw-value" })),
                Err(GatewayError::NotWritable),
                "{layout:?}"
            );
        }
        assert_eq!(fixture.snapshot(), before, "{layout:?}");

        // Each still writes in its own subgroup, nested or holding another's.
        fixture
            .store(&format!("{claudes}/ClaudeOwn#password"), "mine")
            .unwrap();
        assert_eq!(fixture.password_of(claude_entry), "mine");
        fixture.create_in(claudes, "Made").unwrap();
        fixture
            .update_login(agentes_entry, serde_json::json!({ "password": "gw-mine" }))
            .unwrap();
        assert_eq!(fixture.password_of(agentes_entry), "gw-mine");
        fixture
            .create_login(
                serde_json::json!({ "title": "Made", "password": "p", "group": agentess }),
            )
            .unwrap();
        assert_eq!(fixture.password_of(codex_entry), "Planted-value");

        // And in a plain Group in its own subgroup, nested in another's or holding one.
        fixture
            .create_in(&format!("{claudes}/Sub"), "Made")
            .unwrap();
        fixture
            .store(&format!("{claudes}/Sub/ClaudeSub#password"), "mine")
            .unwrap();
        let gw_sub = fixture
            .create_login(serde_json::json!({ "title": "Made", "password": "p", "group": format!("{agentess}/Sub") }))
            .unwrap();
        fixture
            .update_login(
                EntryId::from_hex(&gw_sub).unwrap(),
                serde_json::json!({ "password": "gw-mine" }),
            )
            .unwrap();
        let listed = fixture.gateway.list(&*fixture.shared).unwrap();
        let in_sub = listed
            .items
            .iter()
            .find(|item| item.title == "GwSub")
            .unwrap();
        fixture
            .update_login(
                EntryId::from_hex(&in_sub.reference).unwrap(),
                serde_json::json!({ "password": "gw-mine" }),
            )
            .unwrap();
    }
}

// Every write and every refusal is logged (decided 2026-12-18 on #223).

#[test]
fn every_refused_write_is_logged_with_what_it_named_and_why_and_never_a_value() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    {
        let mut workspace = fixture.workspace();
        let twin = workspace
            .create_group(fixture.vault, fixture.dev, "CI")
            .unwrap();
        for group in [fixture.ci, twin] {
            workspace
                .create_entry(
                    fixture.vault,
                    group,
                    &EntryFields {
                        title: "npm".to_owned(),
                        ..EntryFields::default()
                    },
                )
                .unwrap();
        }
    }
    let unknown = "0".repeat(32);
    let refusals: Vec<(Result<WrittenEntry, AgentError>, &str)> = vec![
        (
            fixture.store(&format!("{unknown}#password"), "secret-1"),
            unknown.as_str(),
        ),
        (
            fixture.store("Dev/CI/npm#password", "secret-2"),
            "Dev/CI/npm",
        ),
        (
            fixture.store("Dev/CI/new#password", "secret-3"),
            "Dev/CI/new",
        ),
        (fixture.store("Nope/x#password", "secret-4"), "Nope/x"),
        (fixture.create_in("Dev/CI", "npm"), "Dev/CI/npm"),
        (fixture.create_in("Nope", "npm"), "Nope/npm"),
        (fixture.create_in("Dev", "GitHub"), "Dev/GitHub"),
    ];
    let records = fixture.records();
    assert_eq!(records.len(), refusals.len(), "{records:?}");
    for ((refused, named), record) in refusals.iter().zip(&records) {
        assert!(refused.is_err(), "{named}");
        assert_eq!(record.outcome, AuditOutcome::Denied, "{named}");
        assert!(record.reason.is_some(), "{named}");
        let entry = record.entry.as_ref().unwrap();
        assert_eq!((entry.uuid.as_str(), entry.title.as_str()), ("", *named));
    }
    let logged = serde_json::to_string(&records).unwrap();
    assert!(!logged.contains("secret-"), "{logged}");
}

#[test]
fn an_allow_that_comes_to_nothing_is_logged_with_why() {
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

    fixture.create_in("Dev/CI", "npm").unwrap_err();

    let record = fixture.last_record();
    assert_eq!(record.outcome, AuditOutcome::Denied);
    assert_eq!(record.decided_by, Some(DecidingRule::Prompt));
    assert_eq!(
        record.reason.as_deref(),
        Some(
            "allowed once at a prompt, but by the time it was written: outside the pairing's \
             own subgroup"
        )
    );
    assert_eq!(record.entry.unwrap().title, "Dev/CI/npm");
}

#[test]
fn an_allowed_change_to_an_entry_hidden_while_asked_never_turns_into_a_create() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    fixture
        .workspace()
        .set_always_ask(fixture.vault, fixture.github, true)
        .unwrap();
    let (shared, vault, github) = (fixture.shared.clone(), fixture.vault, fixture.github);
    fixture.approver.while_asked(move || {
        shared
            .workspace()
            .set_entry_hidden_from_agents(vault, github, true)
            .unwrap();
    });
    fixture.approver.answer(allow());
    let before = fixture.snapshot();

    let refused = fixture.store("Dev/GitHub#password", "agent-value");

    // Hidden, it is unknown to the pairing, as any Entry it doesn't reach is.
    assert_eq!(
        refused,
        Err(AgentError::UnknownReference(
            "Dev/GitHub#password".to_owned()
        ))
    );
    assert_eq!(fixture.snapshot(), before);
    assert_eq!(fixture.titles_in(fixture.dev), ["Bank", "GitHub"]);
    let record = fixture.last_record();
    assert_eq!(record.decided_by, Some(DecidingRule::AlwaysAsk));
    assert_eq!(record.entry.unwrap().uuid, fixture.github.to_hex());
    assert_eq!(
        record.reason.as_deref(),
        Some(
            "allowed once at a prompt, but by the time it was written: no Entry or Group the \
             pairing reaches is there"
        )
    );
}

// Titles and field names (decided 2026-12-18 on #223).

#[test]
fn a_title_or_field_name_that_isnt_one_trimmed_printable_line_is_refused_not_cleaned() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    fixture.gateway_writes_in_scope();
    let before = fixture.snapshot();
    let long = "T".repeat(513);

    for title in ["x\u{202e}y", "a\nb", "zero\u{200b}width", long.as_str()] {
        assert!(
            matches!(
                fixture.create_in("Dev", title),
                Err(AgentError::BadEntry(_))
            ),
            "{title:?}"
        );
        assert!(
            matches!(
                fixture.store(&format!("Dev/{title}#password"), "v"),
                Err(AgentError::BadEntry(_))
            ),
            "{title:?}"
        );
        // A gateway's title is trimmed, as it always was; then the same rule holds.
        if title.trim() == title {
            let login = serde_json::json!({ "title": title, "password": "p", "group": "Dev" });
            assert_eq!(
                fixture.create_login(login),
                Err(GatewayError::InvalidInput(
                    "a login's title is one line of at most 512 characters, without characters \
                     that show as nothing or reorder the text around them"
                )),
                "{title:?}"
            );
        }
    }
    for field in [
        "pass\u{200b}word",
        "\u{ff50}assword",
        " notes",
        "Notes",
        "a\nb",
        "Title",
        "ｕｒｌ",
    ] {
        assert!(
            matches!(
                fixture.store(&format!("Dev/GitHub#{field}"), "v"),
                Err(AgentError::BadEntry(_))
            ),
            "{field:?}"
        );
    }
    // A name that reads like a field the Entry has is refused; the field's own name isn't.
    assert!(matches!(
        fixture.store("Dev/GitHub#account", "v"),
        Err(AgentError::BadEntry(_))
    ));
    let twins = |group: Option<&str>| CreateEntry {
        title: "npm".to_owned(),
        group: group.map(str::to_owned),
        fields: [
            ("Token".to_owned(), "a".to_owned()),
            ("token".to_owned(), "b".to_owned()),
        ]
        .into(),
        ..CreateEntry::default()
    };
    assert!(matches!(
        fixture.claude.handle(
            &*fixture.shared,
            AgentRequest::CreateEntry(twins(Some("Dev")))
        ),
        Err(AgentError::BadEntry(_))
    ));
    assert_eq!(fixture.snapshot(), before);

    // Outside its own subgroup a create's title is trimmed already; a store's isn't, and is
    // refused.
    for title in [" padded", "padded "] {
        assert!(
            matches!(
                fixture.store(&format!("Dev/{title}#password"), "v"),
                Err(AgentError::BadEntry(_))
            ),
            "{title:?}"
        );
    }
    // A slash in a title, or a character that reads as one.
    for title in ["CI\u{ff0f}npm", "a/b"] {
        assert!(
            matches!(
                fixture.create_in("Dev", title),
                Err(AgentError::BadEntry(_))
            ),
            "{title:?}"
        );
    }
    assert!(matches!(
        fixture.store("Dev/CI\u{ff0f}npm#password", "v"),
        Err(AgentError::BadEntry(_))
    ));
    assert_eq!(fixture.snapshot(), before);

    fixture.store("Dev/GitHub#Account", "v").unwrap();
    fixture.create_in("Dev", &"T".repeat(512)).unwrap();
    // create_entry trims its title, as it always did.
    let padded = fixture.create_in("Dev", " padded ").unwrap();
    assert_eq!(padded.reference.path, "Dev/padded"); // In its own subgroup only names that look alike are let through, as they always were.
    fixture
        .claude
        .handle(&*fixture.shared, AgentRequest::CreateEntry(twins(None)))
        .unwrap();
}

#[test]
fn a_new_title_that_reads_like_one_in_its_group_is_refused_as_the_same_title_is() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    fixture.gateway_writes_in_scope();
    let before = fixture.snapshot();

    for title in ["GitHub", "github", "GITHUB", "ＧｉｔＨｕｂ", "𝐆𝐢𝐭𝐇𝐮𝐛"] {
        assert_eq!(
            fixture.create_in("Dev", title),
            Err(AgentError::EntryExists("Dev/GitHub".to_owned())),
            "{title}"
        );
    }
    assert_eq!(
        fixture.store("Dev/github#password", "v"),
        Err(AgentError::EntryExists("Dev/GitHub".to_owned()))
    );
    assert!(matches!(
        fixture.create_login(
            serde_json::json!({ "title": "github", "password": "p", "group": "Dev" })
        ),
        Err(GatewayError::InvalidInput(_))
    ));
    assert_eq!(fixture.snapshot(), before);
    // Bank, Hidden from Agents, isn't one the pairing reads: its title isn't told.
    fixture.create_in("Dev", "bank").unwrap();
    // An accent as one character or as a letter and a combining mark is the same text.
    fixture.create_in("Dev", "Café").unwrap();
    assert_eq!(
        fixture.create_in("Dev", "Cafe\u{301}"),
        Err(AgentError::EntryExists("Dev/Café".to_owned()))
    );
    assert!(matches!(
        fixture.create_login(
            serde_json::json!({ "title": "CAFE\u{301}", "password": "p", "group": "Dev" })
        ),
        Err(GatewayError::InvalidInput(_))
    ));
}

#[test]
fn create_entry_sets_at_most_32_custom_fields_and_32_tags() {
    let fixture = Fixture::new();
    let fields = |count: usize| -> std::collections::BTreeMap<String, String> {
        (0..count)
            .map(|n| (format!("field {n}"), "v".to_owned()))
            .collect()
    };
    let create = |title: &str, count: usize| {
        let request = CreateEntry {
            title: title.to_owned(),
            fields: fields(count),
            ..CreateEntry::default()
        };
        fixture
            .claude
            .handle(&*fixture.shared, AgentRequest::CreateEntry(request))
    };

    assert!(matches!(create("many", 33), Err(AgentError::BadEntry(_))));
    create("enough", 32).unwrap();

    let tagged = |title: &str, count: usize| {
        let request = CreateEntry {
            title: title.to_owned(),
            tags: (0..count).map(|n| format!("tag {n}")).collect(),
            ..CreateEntry::default()
        };
        fixture
            .claude
            .handle(&*fixture.shared, AgentRequest::CreateEntry(request))
    };
    assert!(matches!(
        tagged("many tags", 33),
        Err(AgentError::BadEntry(_))
    ));
    tagged("enough tags", 32).unwrap();
}

// Rungs of the Standing approval ladder a write climbs.

fn approve_until(fixture: &Fixture, group: GroupId, ends_at: i64) {
    fixture
        .workspace()
        .set_standing_approval(
            fixture.vault,
            fixture.claude.pairing(),
            StandingApproval {
                group,
                ends_at: Some(keefast_core::Timestamp::from_unix_seconds(ends_at)),
                shells: false,
            },
        )
        .unwrap();
}

#[test]
fn under_an_ended_standing_approval_a_write_asks() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    approve_until(&fixture, fixture.dev, 1_800_000_000);

    assert!(matches!(
        fixture.create_in("Dev", "npm"),
        Err(AgentError::WriteNeedsApprover { .. })
    ));
    assert_eq!(fixture.approver.prompts().len(), 1);
}

#[test]
fn the_nearest_standing_approval_decides_even_when_it_narrows_its_parents() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    approve_until(&fixture, fixture.ci, 1_800_000_000);

    fixture.create_in("Dev", "npm").unwrap();
    assert!(matches!(
        fixture.create_in("Dev/CI", "npm"),
        Err(AgentError::WriteNeedsApprover { .. })
    ));
}

#[test]
fn an_unreadable_nearest_standing_approval_allows_nothing_unattended() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let key = format!(
        "keefast_AGENT_STANDING_{}_{}",
        fixture.claude.pairing().as_str(),
        fixture.ci.to_hex()
    );
    fixture
        .workspace()
        .set_vault_custom_data(
            fixture.vault,
            &[(key, "not a standing approval".to_owned())],
        )
        .unwrap();

    fixture.create_in("Dev", "npm").unwrap();
    assert!(matches!(
        fixture.create_in("Dev/CI", "npm"),
        Err(AgentError::WriteNeedsApprover { .. })
    ));
}

#[test]
fn with_the_recycle_bin_in_its_scope_a_pairing_writes_nothing_there() {
    let fixture = Fixture::new();
    let root = fixture
        .workspace()
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .root()
        .id();
    let claude = fixture.claude.pairing().clone();
    let junk = {
        let mut workspace = fixture.workspace();
        workspace
            .set_agent_pairing_access(fixture.vault, &claude, vec![root], true)
            .unwrap();
        let junk = workspace
            .create_entry(
                fixture.vault,
                fixture.dev,
                &EntryFields {
                    title: "junk".to_owned(),
                    ..EntryFields::default()
                },
            )
            .unwrap();
        workspace.delete_entry(fixture.vault, junk).unwrap();
        junk
    };
    fixture.claude_writes_in_scope();
    fixture.approve(&claude, root);
    let bin = fixture
        .workspace()
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .root()
        .groups()
        .iter()
        .find(|group| group.entries().iter().any(|entry| entry.id() == junk))
        .unwrap()
        .name()
        .to_owned();
    let before = fixture.snapshot();

    assert_eq!(
        fixture.create_in(&bin, "t"),
        Err(AgentError::UnknownGroup(bin.clone()))
    );
    for reference in [
        format!("{bin}/junk#password"),
        format!("{bin}/new#password"),
        format!("{}#password", junk.to_hex()),
    ] {
        assert_eq!(
            fixture.store(&reference, "x"),
            Err(AgentError::UnknownReference(reference.clone()))
        );
    }
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn storing_an_existing_custom_field_protects_it_from_then_on() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    assert!(!fixture.entry(fixture.github).custom_fields()[0].protected);

    fixture.store("Dev/GitHub#Account", "acct_2").unwrap();

    let github = fixture.entry(fixture.github);
    let account = &github.custom_fields()[0];
    assert_eq!(
        (account.name.as_str(), account.protected),
        ("Account", true)
    );
    assert_eq!(account.value.expose_secret(), "acct_2");
}

// Review of 2026-12-18, second round.

/// Runs `during` on the Vault each time the Approver is asked, as the user would meanwhile.
fn while_asked(
    fixture: &Fixture,
    mut during: impl FnMut(&mut Workspace, VaultId) + Send + 'static,
) {
    let (shared, vault) = (fixture.shared.clone(), fixture.vault);
    fixture.approver.while_asked(move || {
        let mut workspace = shared.workspace();
        during(&mut workspace, vault);
    });
}

/// Edits `entry` as the user does in keefast: `edit` changes its fields, and the version it
/// replaces goes to its history.
fn user_edits(
    workspace: &mut Workspace,
    vault: VaultId,
    entry: EntryId,
    edit: impl Fn(&mut EntryFields),
) {
    let mut fields = EntryFields::from(workspace.entry(vault, entry).unwrap());
    edit(&mut fields);
    workspace.update_entry(vault, entry, &fields).unwrap();
}

/// The own subgroup of `pairing`.
fn own_subgroup(fixture: &Fixture, pairing: &AgentPairingId) -> GroupId {
    let workspace = fixture.workspace();
    let settings = workspace.agent_settings(fixture.vault).unwrap();
    settings.pairing(pairing).unwrap().group()
}

fn custom_values(fixture: &Fixture, entry: EntryId) -> Vec<(String, String)> {
    fixture
        .entry(entry)
        .custom_fields()
        .iter()
        .map(|field| (field.name.clone(), field.value.expose_secret().to_owned()))
        .collect()
}

#[test]
fn a_field_the_entry_has_is_stored_by_its_exact_name_beside_one_that_reads_like_it() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let twins = EntryFields {
        title: "Twins".to_owned(),
        custom_fields: ["token", "Token"]
            .map(|name| CustomField {
                name: name.to_owned(),
                value: SecretString::from(format!("{name}-old")),
                protected: false,
            })
            .into(),
        ..EntryFields::default()
    };
    let own = own_subgroup(&fixture, fixture.claude.pairing());
    let (in_dev, in_own) = {
        let mut workspace = fixture.workspace();
        (
            workspace
                .create_entry(fixture.vault, fixture.dev, &twins)
                .unwrap(),
            workspace.create_entry(fixture.vault, own, &twins).unwrap(),
        )
    };

    for (path, entry) in [("Dev/Twins", in_dev), ("Agents/claude/Twins", in_own)] {
        for name in ["token", "Token"] {
            fixture
                .store(&format!("{path}#{name}"), &format!("{name}-new"))
                .unwrap();
        }
        assert_eq!(
            custom_values(&fixture, entry),
            [
                ("token".to_owned(), "token-new".to_owned()),
                ("Token".to_owned(), "Token-new".to_owned())
            ],
            "{path}"
        );
    }
    // A new name that reads like one of them is refused outside its own subgroup only.
    assert!(matches!(
        fixture.store("Dev/Twins#TOKEN", "v"),
        Err(AgentError::BadEntry(_))
    ));
    fixture.store("Agents/claude/Twins#TOKEN", "v").unwrap();
}

#[test]
fn in_its_own_subgroup_a_pairing_is_refused_only_names_that_arent_one_clean_line_and_what_is_too_big()
 {
    let fixture = Fixture::new();
    let own = own_subgroup(&fixture, fixture.claude.pairing());

    // As on main: titles and field names that only read alike, and a store's title with
    // spaces around it.
    fixture.create_as(&fixture.claude, None, "Fly.io").unwrap();
    fixture.create_as(&fixture.claude, None, "fly.io").unwrap();
    fixture.store("Agents/claude/Fly.io#token", "a").unwrap();
    fixture.store("Agents/claude/Fly.io#Token", "b").unwrap();
    fixture
        .store("Agents/claude/Fly.io#Pass word", "c")
        .unwrap();
    fixture
        .store("Agents/claude/ padded#password", "d")
        .unwrap();
    fixture
        .create_login(serde_json::json!({ "title": "Mine", "password": "p" }))
        .unwrap();
    fixture
        .create_login(serde_json::json!({ "title": "mine", "password": "p" }))
        .unwrap();
    assert_eq!(fixture.titles_in(own), [" padded", "Fly.io", "fly.io"]);

    // What isn't one clean line, or is too big, is refused there too.
    let before = fixture.snapshot();
    let long = "T".repeat(513);
    for title in ["x\u{202e}y", "a\nb", "zero\u{200b}width", long.as_str()] {
        assert!(
            matches!(
                fixture.create_as(&fixture.claude, None, title),
                Err(AgentError::BadEntry(_))
            ),
            "{title:?}"
        );
        assert!(
            matches!(
                fixture.store(&format!("Agents/claude/{title}#password"), "v"),
                Err(AgentError::BadEntry(_))
            ),
            "{title:?}"
        );
    }
    assert!(matches!(
        fixture.store("Agents/claude/Fly.io#to\u{200b}ken", "v"),
        Err(AgentError::BadEntry(_))
    ));
    assert!(matches!(
        fixture.store("Agents/claude/Fly.io#password", &"v".repeat(64 * 1024 + 1)),
        Err(AgentError::BadEntry(_))
    ));
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn an_allowed_write_is_written_only_where_and_as_the_prompt_showed_its_entry() {
    // Named by UUID or by path; renamed, moved, or both, while the user was asked. Renamed to
    // one that reads alike, by path, it is changed too, not a title taken by another.
    for (by_uuid, rename, to_ci) in [
        (true, Some("GitHub (old)"), true),
        (true, Some("GitHub (old)"), false),
        (true, None, true),
        (false, Some("GitHub (old)"), false),
        (false, Some("github"), false),
    ] {
        let fixture = Fixture::new();
        fixture.claude_writes_in_scope();
        let (github, ci) = (fixture.github, fixture.ci);
        while_asked(&fixture, move |workspace, vault| {
            if let Some(title) = rename {
                user_edits(workspace, vault, github, |fields| {
                    fields.title = title.to_owned()
                });
            }
            if to_ci {
                workspace.move_entry(vault, github, ci).unwrap();
            }
        });
        fixture.approver.answer(allow());
        let reference = match by_uuid {
            true => format!("{}#password", github.to_hex()),
            false => "Dev/GitHub#password".to_owned(),
        };

        let refused = fixture.store(&reference, "agent-value");

        let case = (by_uuid, rename, to_ci);
        assert!(
            matches!(refused, Err(AgentError::ChangedWhileAsked(_))),
            "{case:?}: {refused:?}"
        );
        assert_eq!(fixture.password_of(github), "old-password", "{case:?}");
        let record = fixture.last_record();
        assert_eq!(record.outcome, AuditOutcome::Denied);
        assert_eq!(record.decided_by, Some(DecidingRule::Prompt));
        assert_eq!(
            record.reason.as_deref(),
            Some(
                "allowed once at a prompt, but by the time it was written: the Entry's title or \
                 its Group's path was no longer what the prompt showed"
            ),
            "{case:?}"
        );
    }

    // By path, the Entry renamed away and another renamed into its path: neither is written.
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let (github, other) = {
        let mut workspace = fixture.workspace();
        let other = workspace
            .create_entry(
                fixture.vault,
                fixture.dev,
                &EntryFields {
                    title: "Other".to_owned(),
                    password: SecretString::from("other-password".to_owned()),
                    ..EntryFields::default()
                },
            )
            .unwrap();
        (fixture.github, other)
    };
    while_asked(&fixture, move |workspace, vault| {
        user_edits(workspace, vault, github, |fields| {
            fields.title = "GitHub (old)".to_owned()
        });
        user_edits(workspace, vault, other, |fields| {
            fields.title = "GitHub".to_owned()
        });
    });
    fixture.approver.answer(allow());
    assert_eq!(
        fixture.store("Dev/GitHub#password", "agent-value"),
        Err(AgentError::ChangedWhileAsked("Dev/GitHub".to_owned()))
    );
    assert_eq!(fixture.password_of(github), "old-password");
    assert_eq!(fixture.password_of(other), "other-password");
    assert_eq!(
        fixture.last_record().reason.as_deref(),
        Some(
            "allowed once at a prompt, but by the time it was written: another Entry had taken its place"
        )
    );

    // The user's own edit of another field meanwhile is kept in history, and the write they
    // allowed goes ahead.
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let github = fixture.github;
    while_asked(&fixture, move |workspace, vault| {
        user_edits(workspace, vault, github, |fields| {
            fields.username = "edited-by-the-user".to_owned()
        })
    });
    fixture.approver.answer(allow());
    fixture.store("Dev/GitHub#password", "agent-value").unwrap();
    let entry = fixture.entry(github);
    assert_eq!(entry.password().expose_secret(), "agent-value");
    assert_eq!(entry.username(), "edited-by-the-user");
    let history: Vec<_> = entry
        .history()
        .iter()
        .map(|v| v.username().to_owned())
        .collect();
    assert_eq!(history, ["octocat", "edited-by-the-user"]);
}

#[test]
fn a_gateways_allowed_write_is_changed_if_its_login_was_renamed_and_not_found_if_hidden_meanwhile()
{
    for hide in [false, true] {
        let fixture = Fixture::new();
        fixture.gateway_writes_in_scope();
        fixture
            .workspace()
            .set_always_ask(fixture.vault, fixture.github, true)
            .unwrap();
        let github = fixture.github;
        while_asked(&fixture, move |workspace, vault| match hide {
            true => workspace
                .set_entry_hidden_from_agents(vault, github, true)
                .unwrap(),
            false => user_edits(workspace, vault, github, |fields| {
                fields.title = "GitHub (old)".to_owned()
            }),
        });
        fixture.approver.answer(allow());

        let refused = fixture.update_login(github, serde_json::json!({ "password": "gw-value" }));

        assert_eq!(fixture.password_of(github), "old-password");
        let record = fixture.last_record();
        assert_eq!(record.decided_by, Some(DecidingRule::AlwaysAsk));
        if hide {
            assert_eq!(refused, Err(GatewayError::NotFound));
            assert_eq!(
                record.reason.as_deref(),
                Some("allowed once at a prompt, but by the time it was written: not found")
            );
        } else {
            assert_eq!(
                refused,
                Err(GatewayError::WriteNotApproved(Unapproved::Changed))
            );
            assert_eq!(refused.unwrap_err().code(), "not_approved");
            assert_eq!(
                record.reason.as_deref(),
                Some(
                    "allowed once at a prompt, but by the time it was written: the Entry's title \
                     or its Group's path was no longer what the prompt showed"
                )
            );
        }
    }
}

/// Gives `entry` nine versions of history, one short of what the Vault keeps.
fn nine_versions(fixture: &Fixture, entry: EntryId) {
    let mut workspace = fixture.workspace();
    for edit in 0..9 {
        user_edits(&mut workspace, fixture.vault, entry, |fields| {
            fields.notes = format!("edit {edit}")
        });
    }
}

#[test]
fn a_write_that_would_newly_drop_a_version_once_answered_is_not_written() {
    // An Agent's change, asked by the Default agent policy, and a gateway's, asked as Always
    // ask, and each one's in its own subgroup, asked as Always ask: none dropped anything when
    // asked, and the user's edit meanwhile fills the history.
    for (gateway, own) in [(false, false), (true, false), (false, true), (true, true)] {
        let fixture = Fixture::new();
        let (entry, path) = match (gateway, own) {
            (_, false) => (fixture.github, "Dev/GitHub".to_owned()),
            (false, true) => {
                let mine = fixture
                    .store("Agents/claude/Fly.io#token", "token-0")
                    .unwrap();
                (
                    EntryId::from_hex(&mine.reference.uuid).unwrap(),
                    "Agents/claude/Fly.io".to_owned(),
                )
            }
            (true, true) => {
                let login = fixture
                    .create_login(serde_json::json!({ "title": "Shop", "password": "p" }))
                    .unwrap();
                (
                    EntryId::from_hex(&login).unwrap(),
                    "Agents/agentes/Shop".to_owned(),
                )
            }
        };
        nine_versions(&fixture, entry);
        if gateway || own {
            fixture
                .workspace()
                .set_always_ask(fixture.vault, entry, true)
                .unwrap();
        }
        if gateway {
            fixture.gateway_writes_in_scope();
        } else {
            fixture.claude_writes_in_scope();
        }
        while_asked(&fixture, move |workspace, vault| {
            user_edits(workspace, vault, entry, |fields| {
                fields.notes = "edited by the user".to_owned()
            })
        });
        fixture.approver.answer(allow());
        let password = fixture.password_of(entry);

        let case = format!("gateway {gateway}, own {own}");
        if gateway {
            let refused = fixture.update_login(entry, serde_json::json!({ "password": "new" }));
            assert_eq!(
                refused,
                Err(GatewayError::WriteNotApproved(Unapproved::Changed)),
                "{case}"
            );
        } else {
            let field = if own { "token" } else { "password" };
            let refused = fixture.store(&format!("{path}#{field}"), "new");
            assert_eq!(refused, Err(AgentError::ChangedWhileAsked(path)), "{case}");
        }
        let prompt_said = fixture.approver.prompts()[0]
            .write
            .clone()
            .unwrap()
            .drops_history;

        assert_eq!(prompt_said, HistoryDrop::default(), "{case}");
        assert_eq!(fixture.password_of(entry), password, "{case}");
        assert_eq!(fixture.entry(entry).history().len(), 10, "{case}");
        let record = fixture.last_record();
        assert_eq!(record.outcome, AuditOutcome::Denied);
        assert_eq!(
            record.reason.as_deref(),
            Some(
                "allowed once at a prompt, but by the time it was written: it would by then push \
                 more out of the Entry's history than the prompt said"
            ),
            "{case}"
        );
    }
}

#[test]
fn a_write_whose_entry_grew_past_its_history_while_asked_is_not_written() {
    // Asked by the Default agent policy, the change dropped nothing; meanwhile the user makes
    // the Entry bigger than the history holds and clears its history, so the version the change
    // replaces would be lost.
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let github = fixture.github;
    while_asked(&fixture, move |workspace, vault| {
        user_edits(workspace, vault, github, |fields| {
            fields.notes = "n".repeat(7 * 1024 * 1024)
        });
        workspace
            .delete_entry_versions(vault, github, &[0])
            .unwrap();
    });
    fixture.approver.answer(allow());

    assert_eq!(
        fixture.store("Dev/GitHub#password", "new"),
        Err(AgentError::ChangedWhileAsked("Dev/GitHub".to_owned()))
    );
    let said = fixture.approver.prompts()[0]
        .write
        .clone()
        .unwrap()
        .drops_history;
    assert_eq!(said, HistoryDrop::default());
    assert_eq!(fixture.password_of(github), "old-password");
    assert_eq!(
        fixture.last_record().reason.as_deref(),
        Some(
            "allowed once at a prompt, but by the time it was written: it would by then push \
             more out of the Entry's history than the prompt said"
        )
    );
}

#[test]
fn a_change_the_history_cant_keep_says_so_and_how_many_versions_go_with_it() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), fixture.dev);
    let big = {
        let mut workspace = fixture.workspace();
        let big = workspace
            .create_entry(
                fixture.vault,
                fixture.dev,
                &EntryFields {
                    title: "Big".to_owned(),
                    password: SecretString::from("user-0".to_owned()),
                    ..EntryFields::default()
                },
            )
            .unwrap();
        for edit in 1..=2 {
            user_edits(&mut workspace, fixture.vault, big, |fields| {
                fields.password = SecretString::from(format!("user-{edit}"))
            });
        }
        // Past KeePass's default HistoryMaxSize of 6 MiB on its own.
        user_edits(&mut workspace, fixture.vault, big, |fields| {
            fields.notes = "n".repeat(7 * 1024 * 1024)
        });
        big
    };
    assert_eq!(fixture.entry(big).history().len(), 3);
    fixture.approver.answer(Approval::Deny { remember: true });
    fixture.approver.answer(allow());

    assert_eq!(
        fixture.store("Dev/Big#password", "agent-1"),
        Err(AgentError::WriteDenied("Dev/Big".to_owned()))
    );
    assert_eq!(fixture.entry(big).history().len(), 3);
    fixture.store("Dev/Big#password", "agent-1").unwrap();

    for prompt in fixture.approver.prompts() {
        assert_eq!(
            prompt.write.unwrap().drops_history,
            HistoryDrop {
                versions: 3,
                replaced: true
            }
        );
        assert!(!prompt.can_remember);
    }
    assert!(fixture.entry(big).history().is_empty());
    assert_eq!(fixture.password_of(big), "agent-1");
}

#[test]
fn what_a_pairing_names_reaches_the_log_its_messages_and_its_prompts_as_one_clean_line() {
    let fixture = Fixture::new();
    fixture.claude_writes_in_scope();
    let clean =
        |text: &str| !text.contains(['\n', '\u{202e}', '\u{200b}']) && text.chars().count() <= 128;

    // A field's name of 5,007 characters with a line break and a bidi override.
    let name = format!("to\nk\u{202e}en{}", "x".repeat(5_000));
    let refused = fixture.store(&format!("Dev/GitHub#{name}"), "v");
    assert!(matches!(refused, Err(AgentError::BadEntry(_))));
    let field = fixture.last_record().field.unwrap();
    assert!(clean(&field) && field.chars().count() <= 64, "{field:?}");
    assert!(field.ends_with('…'), "{field:?}");

    // A Group's name, echoed in the refusal and logged.
    let group = format!("De\u{202e}v\n{}", "g".repeat(300));
    let refused = fixture.create_in(&group, "npm");
    let Err(AgentError::UnknownGroup(echoed)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(clean(echoed), "{echoed:?}");
    assert!(clean(&fixture.last_record().entry.unwrap().title));

    // A field the user named so is reached by that name, and shown and logged cleanly.
    {
        let mut workspace = fixture.workspace();
        user_edits(&mut workspace, fixture.vault, fixture.github, |fields| {
            fields.custom_fields.push(CustomField {
                name: "Recovery\u{200b}\ncodes".to_owned(),
                value: SecretString::from("user".to_owned()),
                protected: true,
            })
        });
    }
    fixture.approver.answer(Approval::Deny { remember: true });
    let refused = fixture.store("Dev/GitHub#Recovery\u{200b}\ncodes", "v");
    assert!(matches!(refused, Err(AgentError::WriteDenied(_))));
    let prompt = fixture.approver.prompts().pop().unwrap();
    assert_eq!(prompt.write.unwrap().fields, ["Recovery codes"]);
    assert_eq!(
        fixture.last_record().field.as_deref(),
        Some("Recovery codes")
    );
}

#[test]
fn a_store_refused_for_its_reference_echoes_it_as_one_clean_line() {
    let fixture = Fixture::new();
    let clean = |refused: Result<WrittenEntry, AgentError>, expected: fn(&AgentError) -> bool| {
        let error = refused.unwrap_err();
        assert!(expected(&error), "{error:?}");
        let message = error.to_string();
        assert!(
            !message.contains('\n') && !message.contains('\u{202e}'),
            "{message:?}"
        );
    };
    let named = "Nope\n\u{202e}x/Title";
    // Without the switch, outside its own subgroup.
    clean(fixture.store(&format!("{named}#password"), "v"), |error| {
        matches!(error, AgentError::NotOwnEntry(_))
    });
    clean(fixture.store(named, "v"), |error| {
        matches!(error, AgentError::NoField(_))
    });
    // With it, a Group it doesn't reach.
    fixture.claude_writes_in_scope();
    clean(fixture.store(&format!("{named}#password"), "v"), |error| {
        matches!(error, AgentError::UnknownReference(_))
    });
}

#[test]
fn a_gateways_refused_writes_are_logged_with_what_it_named_and_why() {
    let fixture = Fixture::new();

    // A Group it may not write in, without the switch.
    let refused = fixture.create_login(
        serde_json::json!({ "title": "npm", "password": "p", "group": "Dev", "for": { "person": "ana" } }),
    );
    assert_eq!(refused, Err(GatewayError::NotWritable));
    let record = fixture.last_record();
    assert_eq!(
        (record.action, record.outcome),
        (AuditAction::CreateLogin, AuditOutcome::Denied)
    );
    assert_eq!(
        record.reason.as_deref(),
        Some("outside the pairing's own subgroup")
    );
    let entry = record.entry.unwrap();
    assert_eq!((entry.uuid.as_str(), entry.title.as_str()), ("", "Dev/npm"));
    assert_eq!(record.claimed_for.unwrap().person.as_deref(), Some("ana"));

    // A login it doesn't reach.
    let unknown = EntryId::from_hex(&"0".repeat(32)).unwrap();
    assert_eq!(
        fixture.update_login(unknown, serde_json::json!({ "password": "p" })),
        Err(GatewayError::NotFound)
    );
    let record = fixture.last_record();
    assert_eq!(
        (record.action, record.reason.as_deref()),
        (AuditAction::UpdateLogin, Some("not found"))
    );
    assert_eq!(record.entry.unwrap().title, unknown.to_hex());

    // Allowed, but the gateway went away before it was written.
    fixture.gateway_writes_in_scope();
    fixture
        .workspace()
        .set_always_ask(fixture.vault, fixture.github, true)
        .unwrap();
    let call_off = keefast_agent::CallOff::new();
    let went_away = call_off.clone();
    fixture.approver.while_asked(move || went_away.call_off());
    fixture.approver.answer(allow());
    let change: LoginChange =
        serde_json::from_value(serde_json::json!({ "password": "gw" })).unwrap();
    let refused = fixture.gateway.update_login_until(
        &*fixture.shared,
        &fixture.github.to_hex(),
        &change,
        &call_off,
    );
    assert_eq!(
        refused.map(|_| ()),
        Err(GatewayError::WriteNotApproved(Unapproved::Withdrawn))
    );
    assert_eq!(fixture.password_of(fixture.github), "old-password");
    let record = fixture.last_record();
    assert_eq!(record.decided_by, Some(DecidingRule::AlwaysAsk));
    assert_eq!(
        record.reason.as_deref(),
        Some("allowed once at a prompt, but the gateway went away before it was written")
    );
}

#[test]
fn a_revoked_pairings_subgroup_takes_no_scope_writes_and_a_new_pairing_of_its_name_finds_none() {
    let fixture = Fixture::new();
    let root = fixture
        .workspace()
        .readable_vault(fixture.vault)
        .unwrap()
        .vault()
        .root()
        .id();
    let codex_own = own_subgroup(&fixture, fixture.codex.pairing());
    {
        let mut workspace = fixture.workspace();
        for pairing in [fixture.claude.pairing(), fixture.gateway.pairing()] {
            workspace
                .set_agent_pairing_access(fixture.vault, pairing, vec![root], true)
                .unwrap();
        }
        workspace
            .revoke_agent_pairing(fixture.vault, fixture.codex.pairing())
            .unwrap();
    }
    fixture.claude_writes_in_scope();
    fixture.gateway_writes_in_scope();
    fixture.approve(fixture.claude.pairing(), root);
    let before = fixture.snapshot();

    let others = |refused: Result<WrittenEntry, AgentError>| matches!(refused, Err(AgentError::BadEntry(message)) if message.contains("where a pairing writes only in its own subgroup"));
    assert!(others(
        fixture.store("Agents/codex/Planted#password", "planted")
    ));
    assert!(others(fixture.create_in("Agents/codex", "Planted")));
    assert_eq!(
        fixture.create_login(
            serde_json::json!({ "title": "Planted", "password": "p", "group": "Agents/codex" })
        ),
        Err(GatewayError::NotWritable)
    );
    assert_eq!(fixture.snapshot(), before);

    // A new pairing of the name takes that subgroup, with nothing planted in it.
    let codex = fixture
        .workspace()
        .create_agent_pairing(fixture.vault, "codex", vec![], true)
        .unwrap()
        .pairing;
    assert_eq!(codex.group(), codex_own);
    assert!(fixture.titles_in(codex_own).is_empty());
}

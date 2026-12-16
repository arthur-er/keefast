//! Hidden from Agents through `AgentSession` and `GatewaySession` (spec Seam 1, ADR 0016): an
//! Entry marked Hidden from Agents, or in a Group so marked at any depth, is out of every
//! pairing's reach, whatever its Pairing scope says, the whole Vault included. Each pairing is
//! told of it exactly what it is told of an Entry that doesn't exist, and the audit log records
//! the same, so each case here is a pair: the request made while the Entry is Hidden, then again
//! once it is deleted for good. Nothing a pairing writes ever changes it.

mod support;

use std::sync::{Arc, MutexGuard};

use keefast_agent::gateway::{GatewayError, GatewaySession, LoginChange, NewLogin, Resolve};
use keefast_agent::http::HttpRequest;
use keefast_agent::{
    AgentError, AgentRequest, AgentSession, AgentSettingsExt, Approval, AuditRecord, CreateEntry,
    DefaultAgentPolicy, StoreSecret, UseSecrets, WrittenEntry,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::{VaultId, Workspace};
use secrecy::{ExposeSecret, SecretString};
use support::{
    FakeApprover, FakeClock, FakeNetwork, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile,
};
use zeroize::Zeroizing;

/// A Vault whose Agent group, `Agents`, holds the own subgroups of an Agent pairing, `claude`,
/// and a Gateway pairing, `agentes`, both given the whole Vault and both allowed to write, and
/// the Groups `Dev`, `Dev/GitHub` and `Dev/GitHub/CI`. The Default agent policy allows, so that
/// what decides a use here is only whether the pairing reaches the Entry.
struct Fixture {
    shared: Arc<SharedVault>,
    vault: VaultId,
    agent: AgentSession,
    gateway: GatewaySession,
    audit: Arc<MemoryAudit>,
    approver: Arc<FakeApprover>,
    network: Arc<FakeNetwork>,
    root: GroupId,
    agents: GroupId,
    claude: GroupId,
    agentes: GroupId,
    dev: GroupId,
    github: GroupId,
    ci: GroupId,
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
        let github = workspace.create_group(vault, dev, "GitHub").unwrap();
        let ci = workspace.create_group(vault, github, "CI").unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![root], true)
            .unwrap()
            .pairing;
        let agentes = workspace
            .create_gateway_pairing(vault, "agentes", vec![root], true)
            .unwrap()
            .pairing;
        workspace
            .set_default_agent_policy(vault, DefaultAgentPolicy::Allow)
            .unwrap();
        let audit = Arc::new(MemoryAudit::default());
        let approver = FakeApprover::answering([]);
        let network = FakeNetwork::new();
        network.resolves("api.github.com", &["140.82.112.6"]);
        Self {
            agent: AgentSession::new(claude.id().clone(), audit.clone())
                .with_approver(approver.clone())
                .with_transport(network.clone()),
            gateway: GatewaySession::new(agentes.id().clone(), audit.clone()),
            audit,
            approver,
            network,
            root,
            agents,
            claude: claude.group(),
            agentes: agentes.group(),
            dev,
            github,
            ci,
            shared: SharedVault::new(workspace, vault),
            vault,
            _file: file,
        }
    }

    fn workspace(&self) -> MutexGuard<'_, Workspace> {
        self.shared.workspace()
    }

    /// A login called `title` in `group`, with an https website so a Gateway lists it too.
    fn add(&self, group: GroupId, title: &str) -> EntryId {
        let fields = EntryFields {
            title: title.to_owned(),
            username: format!("{title}-user"),
            password: SecretString::from(format!("{title}-secret-value")),
            url: "https://example.com".to_owned(),
            ..EntryFields::default()
        };
        self.workspace()
            .create_entry(self.vault, group, &fields)
            .unwrap()
    }

    fn hide_entry(&self, entry: EntryId, hidden: bool) {
        self.workspace()
            .set_entry_hidden_from_agents(self.vault, entry, hidden)
            .unwrap();
    }

    fn hide_group(&self, group: GroupId, hidden: bool) {
        self.workspace()
            .set_group_hidden_from_agents(self.vault, group, hidden)
            .unwrap();
    }

    /// Deletes `entry` for good, through the Recycle Bin, so the Vault no longer has it.
    fn delete_for_good(&self, entry: EntryId) {
        let mut workspace = self.workspace();
        workspace.delete_entry(self.vault, entry).unwrap();
        workspace.delete_entry(self.vault, entry).unwrap();
        assert!(workspace.entry(self.vault, entry).is_none());
    }

    fn password_of(&self, entry: EntryId) -> String {
        let workspace = self.workspace();
        let entry = workspace.entry(self.vault, entry).unwrap();
        entry.password().expose_secret().to_owned()
    }

    fn history_of(&self, entry: EntryId) -> usize {
        self.workspace()
            .entry(self.vault, entry)
            .unwrap()
            .history()
            .len()
    }

    fn agent_titles(&self) -> Vec<String> {
        let reply = self
            .agent
            .handle(&*self.shared, AgentRequest::ListSecrets)
            .unwrap();
        let mut titles: Vec<String> = reply
            .into_secrets()
            .into_iter()
            .map(|secret| secret.title)
            .collect();
        titles.sort();
        titles
    }

    fn gateway_titles(&self) -> Vec<String> {
        let listing = self.gateway.list(&*self.shared).unwrap();
        let mut titles: Vec<String> = listing.items.iter().map(|i| i.title.clone()).collect();
        titles.sort();
        titles
    }

    fn use_secrets(&self, references: &[&str]) -> Result<Vec<String>, AgentError> {
        let request = AgentRequest::UseSecrets(UseSecrets {
            references: references.iter().map(|r| r.to_string()).collect(),
            command: vec!["gh".to_owned(), "auth".to_owned()],
        });
        self.agent.handle(&*self.shared, request).map(|reply| {
            reply
                .into_values()
                .into_iter()
                .map(|value| value.value().to_owned())
                .collect()
        })
    }

    fn store(&self, reference: &str, value: &str) -> Result<WrittenEntry, AgentError> {
        let request = StoreSecret::new(reference.to_owned(), Zeroizing::new(value.to_owned()));
        self.agent
            .handle(&*self.shared, AgentRequest::Store(request))
            .map(|reply| reply.into_written().unwrap())
    }

    fn create(&self, title: &str) -> Result<WrittenEntry, AgentError> {
        let request = CreateEntry {
            title: title.to_owned(),
            ..CreateEntry::default()
        };
        self.agent
            .handle(&*self.shared, AgentRequest::CreateEntry(request))
            .map(|reply| reply.into_written().unwrap())
    }

    /// What the audit log gained while `f` ran, as JSON.
    fn audited<T>(&self, f: impl FnOnce() -> T) -> (T, Vec<serde_json::Value>) {
        let before = self.audit.records().len();
        let result = f();
        let records = self.audit.records()[before..]
            .iter()
            .map(|record: &AuditRecord| serde_json::to_value(record).unwrap())
            .collect();
        (result, records)
    }
}

fn reference(entry: EntryId) -> String {
    keefast_agent::gateway::reference(entry)
}

fn asking_for_password() -> Resolve {
    serde_json::from_value(serde_json::json!({ "field": "password" })).unwrap()
}

#[test]
fn a_hidden_entry_is_left_out_of_every_listing_until_its_mark_is_cleared() {
    let fixture = Fixture::new();
    fixture.add(fixture.dev, "npm");
    let github = fixture.add(fixture.github, "GitHub token");

    fixture.hide_entry(github, true);
    let hidden = (fixture.agent_titles(), fixture.gateway_titles());
    fixture.hide_entry(github, false);
    let cleared = (fixture.agent_titles(), fixture.gateway_titles());

    assert!(
        !hidden.0.contains(&"GitHub token".to_owned()),
        "{:?}",
        hidden.0
    );
    assert!(hidden.0.contains(&"npm".to_owned()), "{:?}", hidden.0);
    assert!(
        !hidden.1.contains(&"GitHub token".to_owned()),
        "{:?}",
        hidden.1
    );
    assert!(hidden.1.contains(&"npm".to_owned()), "{:?}", hidden.1);
    assert!(
        cleared.0.contains(&"GitHub token".to_owned()),
        "{:?}",
        cleared.0
    );
    assert!(
        cleared.1.contains(&"GitHub token".to_owned()),
        "{:?}",
        cleared.1
    );
}

#[test]
fn a_hidden_group_takes_its_subgroups_and_their_entries_out_of_a_whole_vault_scope() {
    let fixture = Fixture::new();
    fixture.add(fixture.dev, "npm");
    fixture.add(fixture.github, "GitHub token");
    fixture.add(fixture.ci, "CI deploy key");

    fixture.hide_group(fixture.github, true);

    for titles in [fixture.agent_titles(), fixture.gateway_titles()] {
        assert!(titles.contains(&"npm".to_owned()), "{titles:?}");
        assert!(!titles.contains(&"GitHub token".to_owned()), "{titles:?}");
        assert!(!titles.contains(&"CI deploy key".to_owned()), "{titles:?}");
    }
    fixture.hide_group(fixture.github, false);
    for titles in [fixture.agent_titles(), fixture.gateway_titles()] {
        assert!(titles.contains(&"CI deploy key".to_owned()), "{titles:?}");
    }
}

#[test]
fn hiding_the_root_group_leaves_a_whole_vault_pairing_nothing() {
    let fixture = Fixture::new();
    fixture.add(fixture.dev, "npm");
    fixture.add(fixture.claude, "own token");

    fixture.hide_group(fixture.root, true);

    assert!(fixture.agent_titles().is_empty());
    assert!(fixture.gateway_titles().is_empty());
}

#[test]
fn a_hidden_entry_is_unknown_to_run_by_path_and_by_uuid_as_one_that_doesnt_exist() {
    let fixture = Fixture::new();
    let github = fixture.add(fixture.github, "GitHub");
    fixture.hide_entry(github, true);
    let by_uuid = format!("{}#password", github.to_hex());
    let requests: [&[&str]; 2] = [&["Dev/GitHub/GitHub#password"], &[&by_uuid]];

    let hidden: Vec<_> = requests
        .iter()
        .map(|references| fixture.audited(|| fixture.use_secrets(references)))
        .collect();
    fixture.delete_for_good(github);
    let absent: Vec<_> = requests
        .iter()
        .map(|references| fixture.audited(|| fixture.use_secrets(references)))
        .collect();

    assert_eq!(hidden, absent);
    assert_eq!(
        hidden[0].0,
        Err(AgentError::UnknownReference(
            "Dev/GitHub/GitHub#password".to_owned()
        ))
    );
    assert_eq!(hidden[1].0, Err(AgentError::UnknownReference(by_uuid)));
}

#[test]
fn an_entry_in_a_group_hidden_further_up_is_unknown_to_run_as_one_that_doesnt_exist() {
    let fixture = Fixture::new();
    let deploy = fixture.add(fixture.ci, "deploy key");
    fixture.hide_group(fixture.dev, true);
    let by_uuid = format!("{}#password", deploy.to_hex());
    let requests: [&[&str]; 2] = [&["Dev/GitHub/CI/deploy key#password"], &[&by_uuid]];

    let hidden: Vec<_> = requests
        .iter()
        .map(|references| fixture.audited(|| fixture.use_secrets(references)))
        .collect();
    fixture.delete_for_good(deploy);
    let absent: Vec<_> = requests
        .iter()
        .map(|references| fixture.audited(|| fixture.use_secrets(references)))
        .collect();

    assert_eq!(hidden, absent);
    assert!(matches!(hidden[0].0, Err(AgentError::UnknownReference(_))));
}

#[test]
fn a_path_shared_with_a_hidden_entry_names_the_visible_one_as_if_the_hidden_one_were_absent() {
    let fixture = Fixture::new();
    let visible = fixture.add(fixture.github, "token");
    let hidden_twin = fixture.add(fixture.github, "token");
    fixture.hide_entry(hidden_twin, true);
    let path = "Dev/GitHub/token#password";

    let hidden = fixture.audited(|| fixture.use_secrets(&[path]));
    fixture.delete_for_good(hidden_twin);
    let absent = fixture.audited(|| fixture.use_secrets(&[path]));

    assert_eq!(hidden, absent);
    assert_eq!(hidden.0, Ok(vec!["token-secret-value".to_owned()]));
    let audited = &hidden.1[0]["entry"]["uuid"];
    assert_eq!(audited, &serde_json::json!(visible.to_hex()));
}

#[test]
fn a_hidden_entry_is_never_sent_by_http_request_and_is_refused_as_one_that_doesnt_exist() {
    let fixture = Fixture::new();
    let github = fixture.add(fixture.github, "GitHub");
    fixture
        .workspace()
        .set_agent_allowed_hosts(fixture.vault, github, &["api.github.com".to_owned()])
        .unwrap();
    fixture.hide_entry(github, true);
    let send = || {
        let request = HttpRequest {
            method: "GET".to_owned(),
            url: "https://api.github.com/user".to_owned(),
            headers: [(
                "Authorization".to_owned(),
                "Bearer {{secret:Dev/GitHub/GitHub#password}}".to_owned(),
            )]
            .into(),
            ..HttpRequest::default()
        };
        fixture
            .agent
            .handle(&*fixture.shared, AgentRequest::Http(request))
            .err()
    };

    let hidden = fixture.audited(send);
    fixture.delete_for_good(github);
    let absent = fixture.audited(send);

    assert_eq!(hidden, absent);
    assert!(
        matches!(hidden.0, Some(AgentError::UnknownReference(_))),
        "{:?}",
        hidden.0
    );
    assert!(fixture.network.sent().is_empty());
}

#[test]
fn a_hidden_entry_marked_agents_may_reveal_is_never_revealed_and_nobody_is_asked() {
    let fixture = Fixture::new();
    let wallet = fixture.add(fixture.dev, "Wallet");
    fixture
        .workspace()
        .set_agents_may_reveal(fixture.vault, wallet, true)
        .unwrap();
    fixture.hide_entry(wallet, true);
    fixture.approver.answer(Approval::Allow { remember: false });
    let reveal = || {
        fixture
            .agent
            .handle(
                &*fixture.shared,
                AgentRequest::Reveal(format!("{}#password", wallet.to_hex())),
            )
            .err()
    };

    let hidden = fixture.audited(reveal);
    fixture.delete_for_good(wallet);
    let absent = fixture.audited(reveal);

    assert_eq!(hidden, absent);
    assert!(
        matches!(hidden.0, Some(AgentError::UnknownReference(_))),
        "{:?}",
        hidden.0
    );
    assert!(fixture.approver.prompts().is_empty());
}

#[test]
fn the_pairings_reaching_a_hidden_entry_are_none() {
    let fixture = Fixture::new();
    let github = fixture.add(fixture.github, "GitHub");
    let reaching = || -> Vec<String> {
        let workspace = fixture.workspace();
        let vault = workspace.readable_vault(fixture.vault).unwrap().vault();
        keefast_agent::pairings_reading(vault, github)
            .iter()
            .map(|pairing| pairing.name().to_owned())
            .collect()
    };
    assert_eq!(reaching(), ["claude"]);

    fixture.hide_entry(github, true);
    assert!(reaching().is_empty());
    fixture.hide_entry(github, false);
    fixture.hide_group(fixture.dev, true);
    assert!(reaching().is_empty());
}

#[test]
fn store_by_uuid_never_writes_a_hidden_entry_in_the_own_subgroup_and_answers_as_if_absent() {
    let fixture = Fixture::new();
    let token = fixture.add(fixture.claude, "token");
    fixture.hide_entry(token, true);
    let by_uuid = format!("{}#password", token.to_hex());

    let hidden = fixture.audited(|| fixture.store(&by_uuid, "overwritten"));
    let after = (fixture.password_of(token), fixture.history_of(token));
    fixture.delete_for_good(token);
    let absent = fixture.audited(|| fixture.store(&by_uuid, "overwritten"));

    assert_eq!(hidden, absent);
    assert_eq!(hidden.0, Err(AgentError::UnknownReference(by_uuid)));
    assert_eq!(after, ("token-secret-value".to_owned(), 0));
}

/// The choice where "never written" and "exactly like an Entry that doesn't exist" meet: a
/// `store` by path to a Hidden Entry directly in the pairing's own subgroup creates a new
/// Entry beside it, as it would were the Hidden one absent, and leaves the Hidden one as it was.
#[test]
fn store_by_the_path_of_a_hidden_entry_in_the_own_subgroup_creates_a_new_one_beside_it() {
    let fixture = Fixture::new();
    let token = fixture.add(fixture.claude, "token");
    fixture.hide_entry(token, true);

    let written = fixture
        .store("Agents/claude/token#password", "new-value")
        .unwrap();

    assert!(written.created);
    assert_eq!(written.reference.path, "Agents/claude/token");
    assert_ne!(written.reference.uuid, token.to_hex());
    assert_eq!(fixture.password_of(token), "token-secret-value");
    assert_eq!(fixture.history_of(token), 0);
    let stored = EntryId::from_hex(&written.reference.uuid).unwrap();
    assert_eq!(fixture.password_of(stored), "new-value");
    assert_eq!(
        fixture.use_secrets(&["Agents/claude/token#password"]),
        Ok(vec!["new-value".to_owned()])
    );
}

#[test]
fn create_entry_with_the_title_of_a_hidden_entry_in_the_own_subgroup_creates_as_if_absent() {
    let fixture = Fixture::new();
    let token = fixture.add(fixture.claude, "token");
    fixture.hide_entry(token, true);

    let written = fixture.create("token").unwrap();

    assert!(written.created);
    assert_eq!(written.reference.path, "Agents/claude/token");
    assert_ne!(written.reference.uuid, token.to_hex());
    assert_eq!(fixture.password_of(token), "token-secret-value");
}

#[test]
fn a_pairing_whose_own_subgroup_is_hidden_creates_nothing_there_and_isnt_told_where_it_is() {
    for hide in ["the own subgroup", "the Agent group above it"] {
        let fixture = Fixture::new();
        let group = match hide {
            "the own subgroup" => fixture.claude,
            _ => fixture.agents,
        };
        fixture.hide_group(group, true);

        let created = fixture.create("token");
        let stored = fixture.store("Agents/claude/token#password", "value");

        assert_eq!(
            created,
            Err(AgentError::NotOwnEntry("claude/token".to_owned())),
            "{hide}"
        );
        assert_eq!(
            stored,
            Err(AgentError::NotOwnEntry(
                "Agents/claude/token#password".to_owned()
            )),
            "{hide}"
        );
        let workspace = fixture.workspace();
        let own = workspace.group(fixture.vault, fixture.claude).unwrap();
        assert!(own.entries().is_empty(), "{hide}");
    }
}

#[test]
fn a_gateway_resolves_a_hidden_entry_as_one_that_doesnt_exist() {
    let fixture = Fixture::new();
    let github = fixture.add(fixture.github, "GitHub");
    let deploy = fixture.add(fixture.ci, "deploy key");
    fixture.hide_entry(github, true);
    fixture.hide_group(fixture.ci, true);
    let resolve = |entry: EntryId| {
        let reference = reference(entry);
        fixture.audited(|| {
            fixture
                .gateway
                .resolve(&*fixture.shared, &reference, &asking_for_password())
                .err()
        })
    };

    let hidden = [resolve(github), resolve(deploy)];
    fixture.delete_for_good(github);
    fixture.delete_for_good(deploy);
    let absent = [resolve(github), resolve(deploy)];

    assert_eq!(hidden, absent);
    assert_eq!(hidden[0].0, Some(GatewayError::NotFound));
    assert_eq!(hidden[1].0, Some(GatewayError::NotFound));
}

#[test]
fn a_gateways_listing_and_its_etag_are_those_without_the_hidden_entry() {
    let fixture = Fixture::new();
    fixture.add(fixture.dev, "npm");
    let before = fixture.gateway.list(&*fixture.shared).unwrap();

    let github = fixture.add(fixture.github, "GitHub");
    fixture.hide_entry(github, true);
    let hidden = fixture.gateway.list(&*fixture.shared).unwrap();
    fixture.hide_entry(github, false);
    let shown = fixture.gateway.list(&*fixture.shared).unwrap();

    assert_eq!(hidden.items, before.items);
    assert_eq!(hidden.etag, before.etag);
    assert_ne!(shown.etag, before.etag);
}

#[test]
fn a_gateway_never_changes_a_hidden_login_in_its_own_subgroup_and_is_told_not_found() {
    let fixture = Fixture::new();
    let login = fixture.add(fixture.agentes, "Fly.io");
    fixture.hide_entry(login, true);
    let change: LoginChange =
        serde_json::from_value(serde_json::json!({ "password": "overwritten" })).unwrap();
    let update = || {
        fixture.audited(|| {
            fixture
                .gateway
                .update_login(&*fixture.shared, &reference(login), &change)
                .err()
        })
    };

    let hidden = update();
    let after = (fixture.password_of(login), fixture.history_of(login));
    fixture.delete_for_good(login);
    let absent = update();

    assert_eq!(hidden, absent);
    assert_eq!(hidden.0, Some(GatewayError::NotFound));
    assert_eq!(after, ("Fly.io-secret-value".to_owned(), 0));
}

#[test]
fn a_gateway_whose_own_subgroup_is_hidden_creates_nothing_and_is_read_only() {
    let fixture = Fixture::new();
    fixture.hide_group(fixture.agentes, true);
    let login: NewLogin = serde_json::from_value(serde_json::json!({
        "title": "Fly.io",
        "password": "fly-secret-value",
        "website": "https://fly.io",
    }))
    .unwrap();

    let (refused, records) =
        fixture.audited(|| fixture.gateway.create_login(&*fixture.shared, &login).err());

    assert_eq!(refused, Some(GatewayError::ReadOnly));
    let workspace = fixture.workspace();
    let own = workspace.group(fixture.vault, fixture.agentes).unwrap();
    assert!(own.entries().is_empty());
    assert_eq!(
        records[0]["reason"],
        "the pairing's own subgroup is Hidden from Agents"
    );
}

#[test]
fn whoami_names_no_hidden_group_of_the_scope() {
    let fixture = Fixture::new();
    let id = fixture.gateway.pairing().clone();
    fixture
        .workspace()
        .set_agent_pairing_access(fixture.vault, &id, vec![fixture.dev, fixture.ci], true)
        .unwrap();
    fixture.hide_group(fixture.github, true);

    let whoami = fixture.gateway.whoami(&*fixture.shared).unwrap();

    assert_eq!(whoami.subgroups, ["Agents/agentes", "Dev"]);
}

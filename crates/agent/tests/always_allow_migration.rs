//! A Default agent policy of always allow, as an older keefast saved it, migrated to Standing
//! approvals (ADR 0016 "The Default agent policy never allows"; #213 stories 42 and 43).
//!
//! Through the Vault (spec Seam 2): migrating gives each Agent pairing that isn't revoked a
//! Standing approval, with no end date and the shells box unticked, on each Group it reaches,
//! leaves Gateway pairings alone, and sets the policy to ask; the result survives a save and a
//! Merge from either side; a Merge that brings always allow back is migrated again without
//! undoing what the user changed since; and a second run changes nothing.
//!
//! Through `AgentSession` (spec Seam 1): what always allow let an Agent use unasked, the
//! migration lets it use unasked too, logged as decided by a Standing approval, except shells
//! and interpreters, which ask, among them those keefast has listed since (an allow remembered
//! for one is ignored, a deny still denies); a remembered deny and `reveal_secret` are
//! untouched; and always allow not yet migrated allows nothing by itself.

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;

use keefast_agent::http::HttpRequest;
use keefast_agent::{
    AgentDecision, AgentError, AgentPairingId, AgentRequest, AgentSession, AgentSettingsExt,
    AgentUse, Approval, AuditAction, AuditOutcome, DecidingRule, DefaultAgentPolicy,
    StandingApproval, StandingApprovalItem, StandingApprovalsExt, UseSecrets,
};
use keefast_core::{EntryFields, EntryId, GroupId, Timestamp};
use keefast_workspace::{VaultId, Workspace};
use secrecy::SecretString;
use support::{
    FakeApprover, FakeClock, FakeNetwork, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile,
};

const START: u64 = 1_900_000_000;
const MINUTE: Duration = Duration::from_secs(60);
const POLICY: &str = "keefast_DEFAULT_AGENT_POLICY";

/// Sets the Default agent policy to always allow, as an older keefast stored it.
fn set_always_allow(workspace: &mut Workspace, vault: VaultId) {
    workspace
        .set_vault_custom_data(vault, &[(POLICY.to_owned(), "allow".to_owned())])
        .unwrap();
}

/// The Default agent policy as the Vault stores it.
fn stored_policy(workspace: &Workspace, vault: VaultId) -> Option<String> {
    workspace
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .find(|(key, _)| key == POLICY)
        .map(|(_, value)| value)
}

/// `pairing`'s Standing approvals, removed ones left out, by Group.
fn approvals(
    workspace: &Workspace,
    vault: VaultId,
    pairing: &AgentPairingId,
) -> BTreeMap<String, StandingApprovalItem> {
    workspace
        .agent_settings(vault)
        .unwrap()
        .standing_approvals(pairing)
        .map(|item| (item.group().to_hex(), item.clone()))
        .collect()
}

/// A Standing approval on `group` as the migration gives it: no end date, shells box unticked.
fn unattended(group: GroupId) -> StandingApproval {
    StandingApproval {
        group,
        ends_at: None,
        shells: false,
    }
}

/// What `approvals` reads for a migrated pairing given approvals on `groups`.
fn migrated_on(groups: &[GroupId]) -> BTreeMap<String, StandingApprovalItem> {
    groups
        .iter()
        .map(|group| {
            (
                group.to_hex(),
                StandingApprovalItem::Approval(unattended(*group)),
            )
        })
        .collect()
}

/// A Vault file saved with always allow by an older keefast. Its root Group holds `Agents`
/// (the Agent group, with `shared`), `Dev` and `Old`, which is in the Recycle Bin. Its pairings:
/// - `claude`, given `Dev` and `Old`;
/// - `everything`, given the Whole Vault;
/// - `legacy`, stored before Pairing scopes had an item of their own, with the subgroup list
///   `shared` and `Dev`, of which only `shared` is in the Agent group;
/// - `agentes`, a Gateway pairing given `Dev`;
/// - `gone`, revoked.
struct Saved {
    file: VaultFile,
    clock: Arc<FakeClock>,
    root: GroupId,
    shared: GroupId,
    dev: GroupId,
    old: GroupId,
    claude: (AgentPairingId, GroupId),
    everything: (AgentPairingId, GroupId),
    legacy: (AgentPairingId, GroupId),
    agentes: AgentPairingId,
    gone: AgentPairingId,
}

impl Saved {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let clock = FakeClock::at_unix_seconds(START);
        let (mut workspace, vault) = file.open(&clock);
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let shared = workspace.create_group(vault, agents, "shared").unwrap();
        let legacy_own = workspace.create_group(vault, agents, "legacy").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        let old = workspace.create_group(vault, root, "Old").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![dev, old], false)
            .unwrap();
        let everything = workspace
            .create_agent_pairing(vault, "everything", vec![root], false)
            .unwrap();
        let agentes = workspace
            .create_gateway_pairing(vault, "agentes", vec![dev], false)
            .unwrap();
        let gone = workspace
            .create_agent_pairing(vault, "gone", vec![dev], false)
            .unwrap();
        workspace
            .revoke_agent_pairing(vault, gone.pairing.id())
            .unwrap();
        let stored = serde_json::json!({
            "name": "legacy",
            "group": legacy_own.to_hex(),
            "readable": [shared.to_hex(), dev.to_hex()],
            "create": false,
            "token_sha256": "00",
        });
        workspace
            .set_vault_custom_data(
                vault,
                &[(
                    "keefast_AGENT_PAIRING_0123456789abcdef".to_owned(),
                    stored.to_string(),
                )],
            )
            .unwrap();
        let legacy = workspace
            .agent_settings(vault)
            .unwrap()
            .pairings()
            .iter()
            .find(|pairing| pairing.name() == "legacy")
            .unwrap()
            .id()
            .clone();
        workspace.delete_group(vault, old).unwrap();
        set_always_allow(&mut workspace, vault);
        workspace.save_vault(vault).unwrap();
        Self {
            file,
            clock,
            root,
            shared,
            dev,
            old,
            claude: (claude.pairing.id().clone(), claude.pairing.group()),
            everything: (everything.pairing.id().clone(), everything.pairing.group()),
            legacy: (legacy, legacy_own),
            agentes: agentes.pairing.id().clone(),
            gone: gone.pairing.id().clone(),
        }
    }

    fn open(&self) -> (Workspace, VaultId) {
        self.file.open(&self.clock)
    }

    /// Asserts that `workspace`'s copy of the Vault is migrated, as [`Self::new`] left it.
    fn assert_migrated(&self, workspace: &Workspace, vault: VaultId) {
        let (claude, claude_own) = &self.claude;
        let (everything, _) = &self.everything;
        let (legacy, legacy_own) = &self.legacy;
        assert_eq!(
            approvals(workspace, vault, claude),
            migrated_on(&[*claude_own, self.dev])
        );
        // One on the root Group, none on its own subgroup inside it, which would narrow it.
        assert_eq!(
            approvals(workspace, vault, everything),
            migrated_on(&[self.root])
        );
        assert_eq!(
            approvals(workspace, vault, legacy),
            migrated_on(&[*legacy_own, self.shared])
        );
        assert!(approvals(workspace, vault, &self.agentes).is_empty());
        assert!(approvals(workspace, vault, &self.gone).is_empty());
        let settings = workspace.agent_settings(vault).unwrap();
        assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Ask);
        assert_eq!(stored_policy(workspace, vault).as_deref(), Some("ask"));
    }
}

#[test]
fn opening_a_vault_saved_with_always_allow_gives_each_agent_pairing_standing_approvals_on_what_it_reaches()
 {
    let saved = Saved::new();
    let (mut workspace, vault) = saved.open();
    assert!(approvals(&workspace, vault, &saved.claude.0).is_empty());

    assert!(workspace.migrate_always_allow(vault).unwrap());
    workspace.save_vault(vault).unwrap();

    saved.assert_migrated(&workspace, vault);
    let (reopened, vault) = saved.open();
    saved.assert_migrated(&reopened, vault);
    // Nothing went on the Group in the Recycle Bin, or to the revoked pairing.
    let custom_data: Vec<(String, String)> = reopened
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .collect();
    assert!(
        custom_data
            .iter()
            .filter(|(key, _)| key.starts_with("keefast_AGENT_STANDING_"))
            .all(|(key, _)| !key.ends_with(&saved.old.to_hex())
                && !key.contains(saved.gone.as_str())),
        "{custom_data:?}"
    );
}

#[test]
fn the_migration_survives_a_merge_with_a_copy_an_older_keefast_changed_on_either_side() {
    let saved = Saved::new();
    let (mut older_before, before) = saved.open();
    let (mut older_after, after) = saved.open();
    let (mut desktop, vault) = saved.open();

    // An older keefast saves first, then the desktop migrates, Merging it in.
    saved.clock.advance(MINUTE);
    let root = saved.root;
    older_before.create_group(before, root, "Ops").unwrap();
    older_before.save_vault(before).unwrap();
    saved.clock.advance(MINUTE);
    desktop.migrate_always_allow(vault).unwrap();
    desktop.save_vault(vault).unwrap();
    // Another older copy saves after the migration, Merging it in.
    saved.clock.advance(MINUTE);
    older_after.create_group(after, root, "Home").unwrap();
    older_after.save_vault(after).unwrap();
    desktop.save_vault(vault).unwrap();

    for (workspace, vault) in [saved.open(), (desktop, vault), (older_after, after)] {
        saved.assert_migrated(&workspace, vault);
        let groups: Vec<String> = workspace
            .readable_vault(vault)
            .unwrap()
            .vault()
            .root()
            .groups()
            .iter()
            .map(|group| group.name().to_owned())
            .collect();
        assert!(
            groups.contains(&"Ops".to_owned()) && groups.contains(&"Home".to_owned()),
            "{groups:?}"
        );
    }
}

#[test]
fn a_merge_that_brings_always_allow_back_is_migrated_again_leaving_what_the_user_changed() {
    let saved = Saved::new();
    let (mut desktop, vault) = saved.open();
    desktop.migrate_always_allow(vault).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut older, older_vault) = saved.open();
    let (claude, claude_own) = saved.claude.clone();
    let (everything, _) = saved.everything.clone();

    // The user removes one approval, gives another an end date and ticks a third's shells box.
    saved.clock.advance(MINUTE);
    desktop
        .remove_standing_approval(vault, &claude, saved.dev)
        .unwrap();
    let ending = StandingApproval {
        ends_at: Some(Timestamp::from_unix_seconds(START as i64 + 86_400)),
        ..unattended(claude_own)
    };
    desktop
        .set_standing_approval(vault, &claude, ending.clone())
        .unwrap();
    let with_shells = StandingApproval {
        shells: true,
        ..unattended(saved.root)
    };
    desktop
        .set_standing_approval(vault, &everything, with_shells.clone())
        .unwrap();
    desktop.save_vault(vault).unwrap();
    // An older keefast, later, sets always allow again and pairs another Agent.
    saved.clock.advance(MINUTE);
    set_always_allow(&mut older, older_vault);
    let codex = older
        .create_agent_pairing(older_vault, "codex", vec![saved.dev], false)
        .unwrap();
    older.save_vault(older_vault).unwrap();

    desktop.save_vault(vault).unwrap();
    assert_eq!(stored_policy(&desktop, vault).as_deref(), Some("allow"));
    assert!(desktop.migrate_always_allow(vault).unwrap());
    desktop.save_vault(vault).unwrap();

    let (reopened, vault) = saved.open();
    assert_eq!(stored_policy(&reopened, vault).as_deref(), Some("ask"));
    assert_eq!(
        approvals(&reopened, vault, codex.pairing.id()),
        migrated_on(&[codex.pairing.group(), saved.dev])
    );
    assert_eq!(
        approvals(&reopened, vault, &claude),
        BTreeMap::from([(claude_own.to_hex(), StandingApprovalItem::Approval(ending))])
    );
    assert_eq!(
        approvals(&reopened, vault, &everything),
        BTreeMap::from([(
            saved.root.to_hex(),
            StandingApprovalItem::Approval(with_shells)
        )])
    );
}

#[test]
fn a_whole_vault_pairing_whose_approval_was_removed_gets_none_on_its_own_subgroup_when_migrated_again()
 {
    let saved = Saved::new();
    let (mut desktop, vault) = saved.open();
    desktop.migrate_always_allow(vault).unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut older, older_vault) = saved.open();
    let (everything, _) = saved.everything.clone();

    saved.clock.advance(MINUTE);
    desktop
        .remove_standing_approval(vault, &everything, saved.root)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    saved.clock.advance(MINUTE);
    set_always_allow(&mut older, older_vault);
    older.save_vault(older_vault).unwrap();
    desktop.save_vault(vault).unwrap();
    desktop.migrate_always_allow(vault).unwrap();
    desktop.save_vault(vault).unwrap();

    let (reopened, vault) = saved.open();
    assert!(approvals(&reopened, vault, &everything).is_empty());
    assert_eq!(stored_policy(&reopened, vault).as_deref(), Some("ask"));
}

/// The user changes the migrated Vault; then a copy read before the migration, as a Dropbox
/// Vault opened offline from its cache, or a Vault file a sync tool hasn't delivered yet, is
/// migrated on another machine, and the two are Merged: the stale copy saving first when
/// `stale_saves_first`, else the user's.
fn migrate_a_stale_copy_after_the_user_changed_the_vault(stale_saves_first: bool) {
    let saved = Saved::new();
    let (mut stale, stale_vault) = saved.open();
    let (claude, claude_own) = saved.claude.clone();
    saved.clock.advance(MINUTE);
    let (mut desktop, vault) = saved.open();
    desktop.migrate_always_allow(vault).unwrap();
    desktop.save_vault(vault).unwrap();

    saved.clock.advance(MINUTE);
    desktop
        .remove_standing_approval(vault, &claude, saved.dev)
        .unwrap();
    desktop
        .set_default_agent_policy(vault, DefaultAgentPolicy::Deny)
        .unwrap();
    if !stale_saves_first {
        desktop.save_vault(vault).unwrap();
    }
    saved.clock.advance(MINUTE);
    assert!(stale.migrate_always_allow(stale_vault).unwrap());
    stale.save_vault(stale_vault).unwrap();
    desktop.save_vault(vault).unwrap();
    if stale_saves_first {
        stale.save_vault(stale_vault).unwrap();
    }

    for (workspace, vault) in [saved.open(), (desktop, vault), (stale, stale_vault)] {
        assert_eq!(
            approvals(&workspace, vault, &claude),
            migrated_on(&[claude_own]),
            "the approval the user removed came back"
        );
        let settings = workspace.agent_settings(vault).unwrap();
        assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Deny);
    }
}

#[test]
fn a_copy_read_before_the_migration_and_migrated_later_doesnt_undo_what_the_user_changed_since() {
    migrate_a_stale_copy_after_the_user_changed_the_vault(false);
}

#[test]
fn a_copy_migrated_later_and_saved_before_the_users_changes_doesnt_undo_them_either() {
    migrate_a_stale_copy_after_the_user_changed_the_vault(true);
}

#[test]
fn migrating_again_or_a_vault_never_set_to_always_allow_changes_nothing() {
    let saved = Saved::new();
    let (mut workspace, vault) = saved.open();
    workspace.migrate_always_allow(vault).unwrap();
    workspace.save_vault(vault).unwrap();

    assert!(!workspace.migrate_always_allow(vault).unwrap());
    assert!(
        !workspace
            .readable_vault(vault)
            .unwrap()
            .has_unsaved_changes()
    );

    let fresh = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = fresh.open(&saved.clock);
    workspace
        .set_default_agent_policy(vault, DefaultAgentPolicy::Deny)
        .unwrap();
    workspace.save_vault(vault).unwrap();
    assert!(!workspace.migrate_always_allow(vault).unwrap());
    assert!(
        !workspace
            .readable_vault(vault)
            .unwrap()
            .has_unsaved_changes()
    );
    let settings = workspace.agent_settings(vault).unwrap();
    assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Deny);
}

/// A Vault saved with always allow, whose Agent pairing `claude` was given `Dev`, which holds
/// `GitHub`, allowed to go to api.github.com; with nobody to ask unless a test scripts the
/// Approver.
struct Session {
    shared: Arc<SharedVault>,
    vault: VaultId,
    session: AgentSession,
    audit: Arc<MemoryAudit>,
    approver: Arc<FakeApprover>,
    dev: GroupId,
    github: EntryId,
    _file: VaultFile,
}

const GITHUB: &str = "Dev/GitHub#password";

impl Session {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(START));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![dev], false)
            .unwrap();
        let fields = EntryFields {
            title: "GitHub".to_owned(),
            password: SecretString::from("ghp_token_value"),
            ..EntryFields::default()
        };
        let github = workspace.create_entry(vault, dev, &fields).unwrap();
        workspace
            .set_agent_allowed_hosts(vault, github, &["api.github.com".to_owned()])
            .unwrap();
        workspace
            .set_agents_may_reveal(vault, github, true)
            .unwrap();
        set_always_allow(&mut workspace, vault);
        let audit = Arc::new(MemoryAudit::default());
        let approver = FakeApprover::answering([]);
        let network = FakeNetwork::new();
        network.resolves("api.github.com", &["140.82.112.6"]);
        network.answers("https://api.github.com/user", 200, &[], b"{}");
        Self {
            session: AgentSession::new(claude.pairing.id().clone(), audit.clone())
                .with_approver(approver.clone())
                .with_transport(network),
            shared: SharedVault::new(workspace, vault),
            vault,
            audit,
            approver,
            dev,
            github,
            _file: file,
        }
    }

    fn workspace(&self) -> MutexGuard<'_, Workspace> {
        self.shared.workspace()
    }

    fn migrate(&self) {
        assert!(self.workspace().migrate_always_allow(self.vault).unwrap());
    }

    /// Remembers `decision` (`allow` or `deny`) for `program` on `GitHub`, as a keefast that
    /// didn't yet know the program as a shell or interpreter wrote it: this one refuses to.
    fn remembered_before_it_was_listed(&self, program: &str, decision: &str) {
        let key = format!(
            "keefast_AGENT_DECISION_{}_{}_program:{program}",
            self.github.to_hex(),
            self.session.pairing().as_str()
        );
        self.workspace()
            .set_vault_custom_data(self.vault, &[(key, decision.to_owned())])
            .unwrap();
    }

    fn run(&self, program: &str) -> Result<Vec<String>, AgentError> {
        self.run_with(GITHUB, program)
    }

    fn run_with(&self, reference: &str, program: &str) -> Result<Vec<String>, AgentError> {
        self.session
            .handle(
                &*self.shared,
                AgentRequest::UseSecrets(UseSecrets {
                    references: vec![reference.to_owned()],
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

    fn http(&self) -> Result<(), AgentError> {
        self.session
            .handle(
                &*self.shared,
                AgentRequest::Http(HttpRequest {
                    method: "GET".to_owned(),
                    url: "https://api.github.com/user".to_owned(),
                    headers: BTreeMap::from([(
                        "Authorization".to_owned(),
                        format!("Bearer {{{{secret:{GITHUB}}}}}"),
                    )]),
                    ..HttpRequest::default()
                }),
            )
            .map(drop)
    }

    /// Each audit record of a use: its action, outcome and deciding rule.
    fn decided(&self) -> Vec<(AuditAction, AuditOutcome, Option<DecidingRule>)> {
        self.audit
            .records()
            .into_iter()
            .filter(|record| record.entry.is_some())
            .map(|record| (record.action, record.outcome, record.decided_by))
            .collect()
    }
}

#[test]
fn what_always_allow_let_an_agent_use_unasked_the_migration_lets_it_use_unasked() {
    let fixture = Session::new();
    fixture.migrate();

    assert_eq!(fixture.run("gh").unwrap(), ["ghp_token_value"]);
    fixture.http().unwrap();

    assert!(fixture.approver.prompts().is_empty());
    let by_standing_approval = Some(DecidingRule::StandingApproval);
    assert_eq!(
        fixture.decided(),
        [
            (
                AuditAction::Use,
                AuditOutcome::Allowed,
                by_standing_approval
            ),
            (
                AuditAction::HttpRequest,
                AuditOutcome::Allowed,
                by_standing_approval
            ),
        ]
    );
}

#[test]
fn after_the_migration_a_shell_or_an_interpreter_asks() {
    let fixture = Session::new();
    fixture.migrate();

    for program in ["bash", "python3"] {
        let refused = fixture.run(program).unwrap_err();
        assert!(
            matches!(refused, AgentError::NotAllowed { shell: true, .. }),
            "{program}: {refused:?}"
        );
    }
    fixture.approver.answer(Approval::Allow { remember: false });
    assert_eq!(fixture.run("bash").unwrap(), ["ghp_token_value"]);

    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 3);
    assert!(prompts.iter().all(|prompt| !prompt.can_remember));
}

/// `cargo` runs what a project's files define, so keefast now knows it as a shell or
/// interpreter; the keefast that stored always allow didn't, and let it run unasked.
const NEWLY_LISTED: &str = "cargo";

#[test]
fn a_program_now_known_as_a_shell_or_interpreter_asks_after_the_migration() {
    let fixture = Session::new();
    fixture.migrate();

    let refused = fixture.run(NEWLY_LISTED).unwrap_err();

    assert!(
        matches!(refused, AgentError::NotAllowed { shell: true, .. }),
        "{refused:?}"
    );
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(!prompts[0].can_remember);
    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Denied,
            Some(DecidingRule::Prompt)
        )]
    );
}

#[test]
fn an_allow_remembered_before_its_program_was_listed_as_a_shell_asks_after_the_migration() {
    let fixture = Session::new();
    fixture.remembered_before_it_was_listed(NEWLY_LISTED, "allow");
    fixture.migrate();
    fixture.approver.answer(Approval::Allow { remember: true });

    let values = fixture.run(NEWLY_LISTED).unwrap();

    assert_eq!(values, ["ghp_token_value"]);
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(!prompts[0].can_remember);
    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Allowed,
            Some(DecidingRule::Prompt)
        )]
    );
}

#[test]
fn a_deny_remembered_before_its_program_was_listed_as_a_shell_still_denies_after_the_migration() {
    let fixture = Session::new();
    fixture.remembered_before_it_was_listed(NEWLY_LISTED, "deny");
    fixture.migrate();

    let refused = fixture.run(NEWLY_LISTED).unwrap_err();

    assert!(matches!(refused, AgentError::Denied { .. }), "{refused:?}");
    assert!(fixture.approver.prompts().is_empty());
    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Denied,
            Some(DecidingRule::AgentAccessDecision)
        )]
    );
}

#[test]
fn a_remembered_deny_still_denies_after_the_migration() {
    let fixture = Session::new();
    let pairing = fixture.session.pairing().clone();
    fixture
        .workspace()
        .remember_agent_decision(
            fixture.vault,
            fixture.github,
            &pairing,
            &AgentUse::Program("gh".to_owned()),
            AgentDecision::Deny,
        )
        .unwrap();
    fixture.migrate();

    let refused = fixture.run("gh").unwrap_err();

    assert!(matches!(refused, AgentError::Denied { .. }), "{refused:?}");
    assert_eq!(
        fixture.decided(),
        [(
            AuditAction::Use,
            AuditOutcome::Denied,
            Some(DecidingRule::AgentAccessDecision)
        )]
    );
}

#[test]
fn reveal_secret_still_asks_every_time_after_the_migration() {
    let fixture = Session::new();
    fixture.migrate();

    let unattended = fixture
        .session
        .handle(&*fixture.shared, AgentRequest::Reveal(GITHUB.to_owned()))
        .unwrap_err();

    assert!(
        matches!(unattended, AgentError::NoApproverToReveal(_)),
        "{unattended:?}"
    );
    assert_eq!(fixture.approver.prompts().len(), 1);
}

#[test]
fn what_is_hidden_from_agents_stays_unknown_to_a_whole_vault_pairing_after_the_migration() {
    let fixture = Session::new();
    let pairing = fixture.session.pairing().clone();
    {
        let mut workspace = fixture.workspace();
        let vault = fixture.vault;
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        workspace
            .set_agent_pairing_access(vault, &pairing, vec![root], false)
            .unwrap();
        let private = workspace.create_group(vault, root, "Private").unwrap();
        workspace
            .set_group_hidden_from_agents(vault, private, true)
            .unwrap();
        for (group, title) in [(private, "bank"), (fixture.dev, "npm")] {
            let fields = EntryFields {
                title: title.to_owned(),
                password: SecretString::from(format!("{title}_value")),
                ..EntryFields::default()
            };
            let entry = workspace.create_entry(vault, group, &fields).unwrap();
            if title == "npm" {
                workspace
                    .set_entry_hidden_from_agents(vault, entry, true)
                    .unwrap();
            }
        }
    }
    fixture.migrate();

    assert_eq!(fixture.run("gh").unwrap(), ["ghp_token_value"]);
    for hidden in ["Private/bank#password", "Dev/npm#password"] {
        assert_eq!(
            fixture.run_with(hidden, "gh"),
            Err(AgentError::UnknownReference(hidden.to_owned()))
        );
    }
    assert!(fixture.approver.prompts().is_empty());
}

#[test]
fn a_group_hidden_from_agents_gets_no_standing_approval_from_the_migration() {
    let fixture = Session::new();
    let pairing = fixture.session.pairing().clone();
    fixture
        .workspace()
        .set_group_hidden_from_agents(fixture.vault, fixture.dev, true)
        .unwrap();
    let own = {
        let workspace = fixture.workspace();
        let settings = workspace.agent_settings(fixture.vault).unwrap();
        settings.pairing(&pairing).unwrap().group()
    };

    fixture.migrate();

    assert_eq!(
        approvals(&fixture.workspace(), fixture.vault, &pairing),
        migrated_on(&[own])
    );
    assert!(
        !fixture
            .workspace()
            .migrate_always_allow(fixture.vault)
            .unwrap()
    );
    assert_eq!(
        fixture.run("gh"),
        Err(AgentError::UnknownReference(GITHUB.to_owned()))
    );
    // Shown to Agents again, `Dev` asks: no Standing approval was given on it while hidden.
    fixture
        .workspace()
        .set_group_hidden_from_agents(fixture.vault, fixture.dev, false)
        .unwrap();
    let refused = fixture.run("gh").unwrap_err();
    assert!(
        matches!(refused, AgentError::NotAllowed { .. }),
        "{refused:?}"
    );
    assert_eq!(fixture.approver.prompts().len(), 1);
}

#[test]
fn always_allow_not_yet_migrated_allows_nothing_by_itself() {
    let fixture = Session::new();

    let refused = fixture.run("gh").unwrap_err();
    let sent = fixture.http();

    assert!(
        matches!(refused, AgentError::NotAllowed { .. }),
        "{refused:?}"
    );
    assert!(
        matches!(sent, Err(AgentError::NotAllowed { .. })),
        "{sent:?}"
    );
    assert_eq!(fixture.approver.prompts().len(), 2);
    assert!(
        fixture
            .decided()
            .iter()
            .all(|(_, outcome, by)| *outcome == AuditOutcome::Denied
                && *by == Some(DecidingRule::Prompt))
    );
    let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
    assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Ask);
}

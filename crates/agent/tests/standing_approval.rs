//! Standing approvals through `AgentSession` (ADR 0016; spec Seam 1): an Agent pairing given a
//! Standing approval on a Group of its Pairing scope uses that Group's Entries, and its
//! subgroups', with `run` and `http_request` without the Approver being asked, so it works
//! unattended. The nearest Group carrying one decides; a remembered Agent access decision wins
//! over it; it lapses at its end date by the Workspace's clock; it covers shells and interpreters
//! only when its shells box is ticked; it never covers `reveal_secret`; and it never widens what
//! the pairing reaches. The audit log names it as the deciding rule.

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;

use keefast_agent::http::HttpRequest;
use keefast_agent::{
    AgentDecision, AgentError, AgentPairingId, AgentRequest, AgentSession, AgentSettingsError,
    AgentSettingsExt, AgentUse, Approval, AuditOutcome, DecidingRule, StandingApproval,
    StandingApprovalItem, StandingApprovalsExt, UseSecrets, unattended_scope,
};
use keefast_core::{EntryFields, EntryId, GroupId, Timestamp};
use keefast_workspace::{VaultId, Workspace};
use secrecy::SecretString;
use support::{
    FakeApprover, FakeClock, FakeNetwork, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile,
};

const START: u64 = 1_900_000_000;
const HOUR: Duration = Duration::from_secs(3600);

/// A Vault whose root Group holds `Agents` (the Agent group, with `claude`'s own subgroup),
/// `Dev` with its subgroup `CI`, and `Personal`, an Entry in each; and an Agent pairing,
/// `claude`, whose Pairing scope is the Whole Vault, with nobody to ask unless a test scripts
/// the Approver.
struct Fixture {
    shared: Arc<SharedVault>,
    vault: VaultId,
    clock: Arc<FakeClock>,
    session: AgentSession,
    audit: Arc<MemoryAudit>,
    approver: Arc<FakeApprover>,
    network: Arc<FakeNetwork>,
    root: GroupId,
    dev: GroupId,
    ci: GroupId,
    personal: GroupId,
    github: EntryId,
    _file: VaultFile,
}

const GITHUB: &str = "Dev/GitHub#password";
const DEPLOY_KEY: &str = "Dev/CI/deploy key#password";
const BANK: &str = "Personal/bank#password";

impl Fixture {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let clock = FakeClock::at_unix_seconds(START);
        let (mut workspace, vault) = file.open(&clock);
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        let ci = workspace.create_group(vault, dev, "CI").unwrap();
        let personal = workspace.create_group(vault, root, "Personal").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![root], false)
            .unwrap();
        let github = add(&mut workspace, vault, dev, "GitHub");
        add(&mut workspace, vault, ci, "deploy key");
        add(&mut workspace, vault, personal, "bank");
        add(&mut workspace, vault, claude.pairing.group(), "token");
        workspace
            .set_agent_allowed_hosts(vault, github, &["api.github.com".to_owned()])
            .unwrap();
        let audit = Arc::new(MemoryAudit::default());
        let approver = FakeApprover::answering([]);
        let network = FakeNetwork::new();
        network.resolves("api.github.com", &["140.82.112.6"]);
        Self {
            session: AgentSession::new(claude.pairing.id().clone(), audit.clone())
                .with_approver(approver.clone())
                .with_transport(network.clone()),
            audit,
            approver,
            network,
            shared: SharedVault::new(workspace, vault),
            vault,
            clock,
            root,
            dev,
            ci,
            personal,
            github,
            _file: file,
        }
    }

    fn workspace(&self) -> MutexGuard<'_, Workspace> {
        self.shared.workspace()
    }

    fn pairing(&self) -> AgentPairingId {
        self.session.pairing().clone()
    }

    /// Gives `claude` a Standing approval on `group`, ending at `ends_at` if any, covering
    /// shells and interpreters if `shells`.
    fn approve(&self, group: GroupId, ends_at: Option<Timestamp>, shells: bool) {
        let pairing = self.pairing();
        self.workspace()
            .set_standing_approval(
                self.vault,
                &pairing,
                StandingApproval {
                    group,
                    ends_at,
                    shells,
                },
            )
            .unwrap();
    }

    /// Gives `claude` the Pairing scope `scope` and unattended work on it as Connect's
    /// Unattended does: a Standing approval, with no end date and shells covered if `shells`, on
    /// each Group [`unattended_scope`] keeps of its own subgroup and `scope`. Returns those
    /// Groups.
    fn unattended(&self, scope: &[GroupId], shells: bool) -> Vec<GroupId> {
        self.give(scope.to_vec());
        let pairing = self.pairing();
        let groups = {
            let workspace = self.workspace();
            let settings = workspace.agent_settings(self.vault).unwrap();
            let vault = workspace.readable_vault(self.vault).unwrap().vault();
            let paired = settings.pairing(&pairing).unwrap();
            unattended_scope(vault, &settings, paired)
        };
        for group in &groups {
            self.approve(*group, None, shells);
        }
        groups
    }

    /// `claude`'s own subgroup of the Agent group.
    fn own(&self) -> GroupId {
        let settings = self.workspace().agent_settings(self.vault).unwrap();
        settings.pairing(&self.pairing()).unwrap().group()
    }

    fn remove(&self, group: GroupId) {
        let pairing = self.pairing();
        self.workspace()
            .remove_standing_approval(self.vault, &pairing, group)
            .unwrap();
    }

    /// Writes `value` into the Vault under the item `claude`'s Standing approval on `group`
    /// is kept in, as a hand edit or a later keefast would, keyed with `hex` for the Group.
    fn write_item(&self, hex: &str, value: &str) {
        let key = format!("keefast_AGENT_STANDING_{}_{hex}", self.pairing().as_str());
        self.workspace()
            .set_vault_custom_data(self.vault, &[(key, value.to_owned())])
            .unwrap();
    }

    /// Remembers `decision` (`allow` or `deny`) for `program` on `entry`, as a keefast that
    /// didn't yet know the program as a shell or interpreter wrote it: this one refuses to.
    fn remembered_before_it_was_listed(&self, entry: EntryId, program: &str, decision: &str) {
        let key = format!(
            "keefast_AGENT_DECISION_{}_{}_program:{program}",
            entry.to_hex(),
            self.pairing().as_str()
        );
        self.workspace()
            .set_vault_custom_data(self.vault, &[(key, decision.to_owned())])
            .unwrap();
    }

    fn give(&self, scope: Vec<GroupId>) {
        let pairing = self.pairing();
        self.workspace()
            .set_agent_pairing_access(self.vault, &pairing, scope, false)
            .unwrap();
    }

    fn remember(&self, entry: EntryId, program: &str, decision: AgentDecision) {
        let pairing = self.pairing();
        self.workspace()
            .remember_agent_decision(
                self.vault,
                entry,
                &pairing,
                &AgentUse::Program(program.to_owned()),
                decision,
            )
            .unwrap();
    }

    fn entry(&self, title: &str) -> EntryId {
        let workspace = self.workspace();
        let vault = workspace.readable_vault(self.vault).unwrap().vault();
        vault
            .root()
            .all_entries()
            .find(|entry| entry.title() == title)
            .unwrap()
            .id()
    }

    fn now(&self) -> Timestamp {
        self.workspace().now()
    }

    /// Runs `program` with the values `references` name: the values, or why not.
    fn run(&self, program: &str, references: &[&str]) -> Result<Vec<String>, AgentError> {
        self.session
            .handle(
                &*self.shared,
                AgentRequest::UseSecrets(UseSecrets {
                    references: references.iter().map(|r| r.to_string()).collect(),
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

    /// The titles of the Entries the Approver was asked about, in order.
    fn asked_about(&self) -> Vec<String> {
        self.approver
            .prompts()
            .into_iter()
            .map(|prompt| prompt.entry_title)
            .collect()
    }

    /// Each record about an Entry: its title, outcome and deciding rule.
    fn decided(&self) -> Vec<(String, AuditOutcome, Option<DecidingRule>)> {
        self.audit
            .records()
            .into_iter()
            .filter_map(|record| {
                let entry = record.entry?;
                Some((entry.title, record.outcome, record.decided_by))
            })
            .collect()
    }
}

fn add(workspace: &mut Workspace, vault: VaultId, group: GroupId, title: &str) -> EntryId {
    let fields = EntryFields {
        title: title.to_owned(),
        password: SecretString::from(format!("{title}-value")),
        ..EntryFields::default()
    };
    workspace.create_entry(vault, group, &fields).unwrap()
}

fn not_allowed(error: AgentError) -> bool {
    matches!(error, AgentError::NotAllowed { .. })
}

/// Whether `error` refuses a use because what let it use `reference` unasked changed while
/// the Approver was asked about another Entry.
fn no_longer_allowed(error: &AgentError, reference: &str) -> bool {
    matches!(error, AgentError::NoLongerAllowed { reference: named, .. } if named == reference)
}

fn by_standing_approval(title: &str) -> (String, AuditOutcome, Option<DecidingRule>) {
    (
        title.to_owned(),
        AuditOutcome::Allowed,
        Some(DecidingRule::StandingApproval),
    )
}

#[test]
fn a_use_of_an_entry_in_an_approved_group_or_its_subgroups_is_allowed_without_asking() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);

    let values = fixture.run("gh", &[GITHUB, DEPLOY_KEY]).unwrap();

    assert_eq!(values, ["GitHub-value", "deploy key-value"]);
    assert!(fixture.asked_about().is_empty(), "the Approver was asked");
    assert_eq!(
        fixture.decided(),
        [
            by_standing_approval("GitHub"),
            by_standing_approval("deploy key"),
        ]
    );
}

#[test]
fn a_use_outside_every_approved_group_asks_as_before() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);

    let refused = fixture.run("gh", &[BANK]).unwrap_err();

    assert!(not_allowed(refused));
    assert_eq!(fixture.asked_about(), ["bank"]);
    assert_eq!(
        fixture.decided(),
        [(
            "bank".to_owned(),
            AuditOutcome::Denied,
            Some(DecidingRule::Prompt)
        )]
    );
}

#[test]
fn an_approval_on_the_root_group_covers_the_whole_vault() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, false);

    let values = fixture
        .run(
            "gh",
            &[GITHUB, DEPLOY_KEY, BANK, "Agents/claude/token#password"],
        )
        .unwrap();

    assert_eq!(values.len(), 4);
    assert!(fixture.asked_about().is_empty());
}

#[test]
fn a_remembered_deny_for_the_entry_and_program_beats_the_standing_approval() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    fixture.remember(fixture.github, "curl", AgentDecision::Deny);

    let denied = fixture.run("curl", &[GITHUB]).unwrap_err();
    let other_program = fixture.run("gh", &[GITHUB]);

    assert!(matches!(denied, AgentError::Denied { .. }), "{denied:?}");
    assert!(other_program.is_ok());
    assert!(fixture.asked_about().is_empty());
    assert_eq!(
        fixture.decided(),
        [
            (
                "GitHub".to_owned(),
                AuditOutcome::Denied,
                Some(DecidingRule::AgentAccessDecision)
            ),
            by_standing_approval("GitHub"),
        ]
    );
}

#[test]
fn a_remembered_allow_works_where_no_standing_approval_does() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    let bank = fixture.entry("bank");
    fixture.remember(bank, "gh", AgentDecision::Allow);

    let values = fixture.run("gh", &[BANK]).unwrap();

    assert_eq!(values, ["bank-value"]);
    assert!(fixture.asked_about().is_empty());
    assert_eq!(
        fixture.decided(),
        [(
            "bank".to_owned(),
            AuditOutcome::Allowed,
            Some(DecidingRule::AgentAccessDecision)
        )]
    );
}

#[test]
fn an_approval_allows_until_its_end_date_and_not_from_then_on_without_a_restart() {
    let fixture = Fixture::new();
    let ends_at = Timestamp::from_unix_seconds(START as i64 + 2 * 3600);
    fixture.approve(fixture.dev, Some(ends_at), false);

    let before = fixture.run("gh", &[GITHUB]);
    fixture.clock.advance(2 * HOUR - Duration::from_secs(1));
    let last_second = fixture.run("gh", &[GITHUB]);
    fixture.clock.advance(Duration::from_secs(1));
    let at_the_end = fixture.run("gh", &[GITHUB]);

    assert!(before.is_ok());
    assert!(last_second.is_ok());
    assert!(not_allowed(at_the_end.unwrap_err()));
    assert_eq!(fixture.asked_about(), ["GitHub"]);
    assert_eq!(fixture.now(), ends_at);
}

#[test]
fn a_deny_remembered_before_its_program_was_listed_as_a_shell_beats_an_approval_covering_shells() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, true);
    fixture.remembered_before_it_was_listed(fixture.github, "cargo", "deny");

    let refused = fixture.run("cargo", &[GITHUB]).unwrap_err();

    assert!(matches!(refused, AgentError::Denied { .. }), "{refused:?}");
    assert!(fixture.asked_about().is_empty());
    assert_eq!(
        fixture.decided(),
        [(
            "GitHub".to_owned(),
            AuditOutcome::Denied,
            Some(DecidingRule::AgentAccessDecision)
        )]
    );
}

#[test]
fn an_allow_remembered_before_its_program_was_listed_as_a_shell_leaves_it_to_an_approval_covering_shells()
 {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, true);
    fixture.remembered_before_it_was_listed(fixture.github, "cargo", "allow");

    let values = fixture.run("cargo", &[GITHUB]).unwrap();

    assert_eq!(values, ["GitHub-value"]);
    assert!(fixture.asked_about().is_empty());
    assert_eq!(fixture.decided(), [by_standing_approval("GitHub")]);
}

#[test]
fn an_allow_remembered_before_its_program_was_listed_as_a_shell_asks_under_an_approval_without_shells()
 {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    fixture.remembered_before_it_was_listed(fixture.github, "cargo", "allow");
    fixture.approver.answer(Approval::Allow { remember: true });

    let values = fixture.run("cargo", &[GITHUB]).unwrap();

    assert_eq!(values, ["GitHub-value"]);
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 1);
    assert!(!prompts[0].can_remember);
    assert_eq!(
        fixture.decided(),
        [(
            "GitHub".to_owned(),
            AuditOutcome::Allowed,
            Some(DecidingRule::Prompt)
        )]
    );
}

#[test]
fn an_ended_approval_given_a_later_end_date_allows_again() {
    let fixture = Fixture::new();
    let ends_at = Timestamp::from_unix_seconds(START as i64 + 3600);
    fixture.approve(fixture.dev, Some(ends_at), false);
    fixture.clock.advance(2 * HOUR);
    assert!(fixture.run("gh", &[GITHUB]).is_err());

    fixture.approve(fixture.dev, None, false);

    assert!(fixture.run("gh", &[GITHUB]).is_ok());
}

#[test]
fn shells_and_interpreters_ask_unless_the_approvals_shells_box_is_ticked() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    fixture.approver.answer(Approval::Allow { remember: true });

    let asked = fixture.run("bash", &[GITHUB]).unwrap();
    let unanswered = fixture.run("python3", &[GITHUB]).unwrap_err();
    fixture.approve(fixture.dev, None, true);
    let ticked = fixture.run("bash", &[GITHUB, DEPLOY_KEY]).unwrap();

    assert_eq!(asked, ["GitHub-value"]);
    assert!(not_allowed(unanswered));
    // Asked as today: once for each, never offering to remember the answer.
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(prompts.iter().all(|prompt| !prompt.can_remember));
    let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
    assert_eq!(settings.decisions_on(fixture.github).count(), 0);
    assert_eq!(ticked, ["GitHub-value", "deploy key-value"]);
    assert_eq!(
        fixture.decided()[2..],
        [
            by_standing_approval("GitHub"),
            by_standing_approval("deploy key"),
        ]
    );
}

#[test]
fn unattended_on_the_whole_vault_never_reaches_what_is_hidden_and_shells_ask_unless_covered() {
    let fixture = Fixture::new();
    fixture
        .workspace()
        .set_group_hidden_from_agents(fixture.vault, fixture.personal, true)
        .unwrap();

    // The Whole Vault as a scope picker may send it: the root Group, beside Groups ticked before
    // it, one of them Hidden from Agents. Only the root Group gets an approval.
    let given = fixture.unattended(&[fixture.dev, fixture.root, fixture.personal], false);
    fixture.approver.answer(Approval::Allow { remember: false });
    let unasked = fixture.run("gh", &[GITHUB, DEPLOY_KEY]).unwrap();
    // cargo, which programs.rs lists as running code, asks under an approval without shells.
    let asked = fixture.run("cargo", &[GITHUB]).unwrap();
    let hidden = fixture.run("gh", &[BANK]).unwrap_err();
    fixture.unattended(&[fixture.root], true);
    let covered = fixture.run("cargo", &[GITHUB]).unwrap();

    assert_eq!(given, [fixture.root]);
    assert_eq!(unasked, ["GitHub-value", "deploy key-value"]);
    assert_eq!(asked, ["GitHub-value"]);
    assert!(
        matches!(hidden, AgentError::UnknownReference(_)),
        "{hidden:?}"
    );
    assert_eq!(covered, ["GitHub-value"]);
    assert_eq!(fixture.asked_about(), ["GitHub"]);
    assert_eq!(
        fixture.decided().last(),
        Some(&by_standing_approval("GitHub"))
    );
}

#[test]
fn unattended_on_groups_one_inside_another_approves_the_outer_one_and_its_own_subgroup() {
    let fixture = Fixture::new();

    let given = fixture.unattended(&[fixture.ci, fixture.dev], false);

    assert_eq!(given, [fixture.own(), fixture.dev]);
    let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
    let approved: Vec<GroupId> = settings
        .standing_approvals(&fixture.pairing())
        .map(StandingApprovalItem::group)
        .collect();
    assert_eq!(approved.len(), 2, "{approved:?}");
    assert!(approved.contains(&fixture.own()) && approved.contains(&fixture.dev));
}

#[test]
fn unattended_on_chosen_groups_uses_its_own_entries_without_asking_too() {
    let fixture = Fixture::new();

    let given = fixture.unattended(&[fixture.dev], false);
    let own = fixture
        .run("gh", &["Agents/claude/token#password"])
        .unwrap();
    let chosen = fixture.run("gh", &[GITHUB]).unwrap();

    assert_eq!(given, [fixture.own(), fixture.dev]);
    assert_eq!(own, ["token-value"]);
    assert_eq!(chosen, ["GitHub-value"]);
    assert!(fixture.asked_about().is_empty());
    assert_eq!(
        fixture.decided(),
        [
            by_standing_approval("token"),
            by_standing_approval("GitHub")
        ]
    );
}

#[test]
fn unattended_gives_no_approval_on_its_own_subgroup_while_that_is_hidden_from_agents() {
    let fixture = Fixture::new();
    let own = fixture.own();
    fixture
        .workspace()
        .set_group_hidden_from_agents(fixture.vault, own, true)
        .unwrap();

    let given = fixture.unattended(&[fixture.dev], false);

    assert_eq!(given, [fixture.dev]);
}

#[test]
fn a_shell_with_no_approver_to_ask_is_told_only_a_standing_approval_with_its_shells_box_ticked_runs_it_unasked()
 {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);

    let refused = fixture.run("bash", &[GITHUB]).unwrap_err();
    let program = fixture.run("gh", &[BANK]).unwrap_err();

    assert!(
        matches!(refused, AgentError::NotAllowed { shell: true, .. }),
        "{refused:?}"
    );
    let told = refused.to_string();
    assert!(told.contains("bash"), "{told}");
    assert!(told.contains("\"also shells and interpreters\""), "{told}");
    assert!(!told.contains("Entry editor"), "{told}");
    // Any other program is still pointed to the Entry editor too.
    assert!(not_allowed(program));
}

#[test]
fn a_run_naming_secrets_from_several_groups_proceeds_unasked_only_if_each_is_allowed() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);

    let unattended = fixture.run("gh", &[GITHUB, BANK]).unwrap_err();
    fixture.approver.answer(Approval::Allow { remember: false });
    let answered = fixture.run("gh", &[GITHUB, BANK]).unwrap();

    assert!(not_allowed(unattended));
    assert_eq!(answered, ["GitHub-value", "bank-value"]);
    // Only the Entry no approval covers was asked about, each time.
    assert_eq!(fixture.asked_about(), ["bank", "bank"]);
}

#[test]
fn an_approval_that_ends_while_another_entry_is_asked_about_hands_out_nothing() {
    let fixture = Fixture::new();
    let ends_at = Timestamp::from_unix_seconds(START as i64 + 60);
    fixture.approve(fixture.dev, Some(ends_at), false);
    let clock = fixture.clock.clone();
    fixture
        .approver
        .while_asked(move || clock.advance(Duration::from_secs(120)));
    fixture.approver.answer(Approval::Allow { remember: false });

    let refused = fixture.run("gh", &[GITHUB, BANK]).unwrap_err();
    fixture.approver.answer(Approval::Allow { remember: false });
    fixture.approver.answer(Approval::Allow { remember: false });
    let retried = fixture.run("gh", &[GITHUB, BANK]).unwrap();

    assert!(no_longer_allowed(&refused, GITHUB), "{refused:?}");
    // The retry asks about the Entry the ended approval covered, as any use of it now does.
    assert_eq!(fixture.asked_about(), ["bank", "GitHub", "bank"]);
    assert_eq!(retried, ["GitHub-value", "bank-value"]);
    assert_eq!(
        fixture.decided()[..2],
        [
            (
                "bank".to_owned(),
                AuditOutcome::Allowed,
                Some(DecidingRule::Prompt)
            ),
            ("GitHub".to_owned(), AuditOutcome::Denied, None),
        ]
    );
}

#[test]
fn an_approval_removed_while_another_entry_is_asked_about_hands_out_nothing() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    let (shared, vault, pairing, dev) = (
        fixture.shared.clone(),
        fixture.vault,
        fixture.pairing(),
        fixture.dev,
    );
    fixture.approver.while_asked(move || {
        shared
            .workspace()
            .remove_standing_approval(vault, &pairing, dev)
            .unwrap();
    });
    fixture.approver.answer(Approval::Allow { remember: false });

    let refused = fixture.run("gh", &[BANK, GITHUB]).unwrap_err();

    assert!(no_longer_allowed(&refused, GITHUB), "{refused:?}");
    assert_eq!(fixture.asked_about(), ["bank"]);
}

#[test]
fn a_deny_remembered_while_another_entry_is_asked_about_refuses_the_use() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    let (shared, vault, pairing, github) = (
        fixture.shared.clone(),
        fixture.vault,
        fixture.pairing(),
        fixture.github,
    );
    fixture.approver.while_asked(move || {
        shared
            .workspace()
            .remember_agent_decision(
                vault,
                github,
                &pairing,
                &AgentUse::Program("gh".to_owned()),
                AgentDecision::Deny,
            )
            .unwrap();
    });
    fixture.approver.answer(Approval::Allow { remember: false });

    let refused = fixture.run("gh", &[GITHUB, BANK]).unwrap_err();

    assert!(matches!(refused, AgentError::Denied { .. }), "{refused:?}");
    assert_eq!(
        fixture.decided()[1..],
        [(
            "GitHub".to_owned(),
            AuditOutcome::Denied,
            Some(DecidingRule::AgentAccessDecision)
        )]
    );
}

#[test]
fn a_use_refused_at_a_prompt_logs_no_allow_for_the_entries_it_would_have_used_unasked() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);
    fixture.approver.answer(Approval::Deny { remember: false });

    let refused = fixture.run("gh", &[GITHUB, BANK]).unwrap_err();

    assert!(matches!(refused, AgentError::Denied { .. }), "{refused:?}");
    assert_eq!(
        fixture.decided(),
        [(
            "bank".to_owned(),
            AuditOutcome::Denied,
            Some(DecidingRule::Prompt)
        )]
    );
}

#[test]
fn reveal_secret_still_asks_every_time_whatever_the_standing_approval() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, true);
    fixture
        .workspace()
        .set_agents_may_reveal(fixture.vault, fixture.github, true)
        .unwrap();

    let unattended = fixture
        .session
        .handle(&*fixture.shared, AgentRequest::Reveal(GITHUB.to_owned()))
        .unwrap_err();
    fixture.approver.answer(Approval::Allow { remember: true });
    let answered = fixture
        .session
        .handle(&*fixture.shared, AgentRequest::Reveal(GITHUB.to_owned()));

    assert!(
        matches!(unattended, AgentError::NoApproverToReveal(_)),
        "{unattended:?}"
    );
    assert!(answered.is_ok());
    let prompts = fixture.approver.prompts();
    assert_eq!(prompts.len(), 2);
    assert!(prompts.iter().all(|prompt| prompt.reveal));
    assert!(
        fixture
            .decided()
            .iter()
            .all(|(_, _, by)| *by == Some(DecidingRule::Prompt))
    );
}

#[test]
fn a_nearer_approval_narrows_a_farther_one() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, true);
    fixture.approve(fixture.ci, None, false);

    let shell_in_dev = fixture.run("bash", &[GITHUB]);
    let shell_in_ci = fixture.run("bash", &[DEPLOY_KEY]);
    let gh_in_ci = fixture.run("gh", &[DEPLOY_KEY]);

    assert!(shell_in_dev.is_ok());
    assert!(not_allowed(shell_in_ci.unwrap_err()));
    assert!(gh_in_ci.is_ok());
    assert_eq!(fixture.asked_about(), ["deploy key"]);
}

#[test]
fn an_ended_nearer_approval_leaves_its_group_to_ask_whatever_a_farther_one_allows() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, false);
    let ends_at = Timestamp::from_unix_seconds(START as i64 + 3600);
    fixture.approve(fixture.ci, Some(ends_at), false);
    fixture.clock.advance(HOUR);

    assert!(not_allowed(fixture.run("gh", &[DEPLOY_KEY]).unwrap_err()));
    assert!(fixture.run("gh", &[GITHUB]).is_ok());
}

/// Values this version can't read in full: of the wrong type, not an object, missing a key,
/// with a key it doesn't know, or out of range.
const UNREADABLE: &[&str] = &[
    r#"{"ends_at":"2027-01-01","shells":false}"#,
    r#"{"ends_at":null,"shells":"yes"}"#,
    r#"{"ends_at":1.5,"shells":true}"#,
    r#"{"ends_at":-1,"shells":true}"#,
    r#"{"ends_at":9223372036854775807,"shells":true}"#,
    r#"{"ends_at":18446744073709551615,"shells":true}"#,
    "[]",
    "{}",
    "true",
    "not JSON",
    r#"{"ends_at":null}"#,
    r#"{"shells":true}"#,
    r#"{"version":2,"until":1900003600}"#,
    r#"{"ends_at":null,"shells":false,"programs":["gh"]}"#,
];

#[test]
fn an_approval_this_version_cant_read_allows_nothing_and_stops_the_search_upward() {
    for value in UNREADABLE {
        let fixture = Fixture::new();
        fixture.approve(fixture.root, None, true);
        fixture.write_item(&fixture.ci.to_hex(), value);

        let shell_in_ci = fixture.run("bash", &[DEPLOY_KEY]);
        let program_in_ci = fixture.run("gh", &[DEPLOY_KEY]);
        let shell_in_dev = fixture.run("bash", &[GITHUB]);

        assert!(not_allowed(shell_in_ci.unwrap_err()), "{value}");
        assert!(not_allowed(program_in_ci.unwrap_err()), "{value}");
        assert!(shell_in_dev.is_ok(), "{value}");
        let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
        assert_eq!(
            settings.standing_approval(&fixture.pairing(), fixture.ci),
            Some(&StandingApprovalItem::Unreadable(fixture.ci)),
            "{value}"
        );
    }
}

#[test]
fn an_approval_this_version_cant_read_is_removed_like_any_other() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, false);
    fixture.write_item(&fixture.ci.to_hex(), r#"{"version":2}"#);
    assert!(not_allowed(fixture.run("gh", &[DEPLOY_KEY]).unwrap_err()));

    fixture.remove(fixture.ci);

    assert!(fixture.run("gh", &[DEPLOY_KEY]).is_ok());
}

#[test]
fn an_item_keyed_otherwise_than_keefast_writes_it_is_no_standing_approval() {
    let fixture = Fixture::new();
    fixture.approve(fixture.ci, None, false);
    let hex = fixture.ci.to_hex();
    let hyphenated = format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    for key in [hex.to_uppercase(), hyphenated, format!(" {hex}")] {
        fixture.write_item(&key, r#"{"ends_at":null,"shells":true}"#);
    }

    let shell = fixture.run("bash", &[DEPLOY_KEY]);
    fixture.remove(fixture.ci);
    let removed = fixture.run("gh", &[DEPLOY_KEY]);

    assert!(not_allowed(shell.unwrap_err()));
    assert!(not_allowed(removed.unwrap_err()));
    let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
    assert_eq!(settings.standing_approvals(&fixture.pairing()).count(), 0);
}

#[test]
fn removing_an_approval_takes_effect_on_the_next_request() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, false);
    fixture.approve(fixture.ci, None, true);
    assert!(fixture.run("bash", &[DEPLOY_KEY]).is_ok());

    fixture.remove(fixture.ci);
    // The farther approval answers again once the nearer one is gone: it covers no shells.
    let shell = fixture.run("bash", &[DEPLOY_KEY]);
    let program = fixture.run("gh", &[DEPLOY_KEY]);
    fixture.remove(fixture.root);
    let none_left = fixture.run("gh", &[DEPLOY_KEY]);

    assert!(not_allowed(shell.unwrap_err()));
    assert!(program.is_ok());
    assert!(not_allowed(none_left.unwrap_err()));
    let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
    assert_eq!(settings.standing_approvals(&fixture.pairing()).count(), 0);
}

#[test]
fn http_request_to_an_allowed_host_proceeds_unasked_under_a_standing_approval() {
    let fixture = Fixture::new();
    fixture.approve(fixture.dev, None, false);

    let response = fixture
        .session
        .handle(
            &*fixture.shared,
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
        .unwrap()
        .into_http()
        .unwrap();

    assert_eq!(response.status, 200);
    assert_eq!(fixture.network.sent().len(), 1);
    assert!(fixture.asked_about().is_empty());
    assert_eq!(fixture.decided(), [by_standing_approval("GitHub")]);
}

/// An `http_request` to `url` sending the values `references` name, one header each.
fn http(url: &str, references: &[&str]) -> AgentRequest {
    AgentRequest::Http(HttpRequest {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers: references
            .iter()
            .enumerate()
            .map(|(at, reference)| {
                (
                    format!("X-Secret-{at}"),
                    format!("{{{{secret:{reference}}}}}"),
                )
            })
            .collect(),
        ..HttpRequest::default()
    })
}

#[test]
fn http_request_under_a_standing_approval_to_a_host_the_entry_doesnt_allow_is_refused() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, true);
    fixture.network.resolves("evil.example", &["203.0.113.9"]);

    let refused = fixture
        .session
        .handle(&*fixture.shared, http("https://evil.example/", &[GITHUB]))
        .unwrap_err();

    assert!(
        matches!(refused, AgentError::HostNotAllowed { .. }),
        "{refused:?}"
    );
    assert!(fixture.network.sent().is_empty());
    assert!(fixture.asked_about().is_empty());
}

#[test]
fn an_http_request_whose_approval_ends_while_another_entry_is_asked_about_sends_nothing() {
    let fixture = Fixture::new();
    let bank = fixture.entry("bank");
    fixture
        .workspace()
        .set_agent_allowed_hosts(fixture.vault, bank, &["api.github.com".to_owned()])
        .unwrap();
    let ends_at = Timestamp::from_unix_seconds(START as i64 + 60);
    fixture.approve(fixture.dev, Some(ends_at), false);
    let clock = fixture.clock.clone();
    fixture
        .approver
        .while_asked(move || clock.advance(Duration::from_secs(120)));
    fixture.approver.answer(Approval::Allow { remember: false });

    let refused = fixture
        .session
        .handle(
            &*fixture.shared,
            http("https://api.github.com/user", &[GITHUB, BANK]),
        )
        .unwrap_err();

    assert!(no_longer_allowed(&refused, GITHUB), "{refused:?}");
    assert_eq!(fixture.asked_about(), ["bank"]);
    assert!(fixture.network.sent().is_empty());
}

#[test]
fn an_approval_never_widens_what_the_pairing_reaches() {
    let fixture = Fixture::new();
    fixture.give(vec![fixture.dev]);
    fixture.approve(fixture.dev, None, true);
    let pairing = fixture.pairing();

    // Its approvals reach only Groups it reaches, so only its scope's Entries are named.
    let outside = fixture.run("gh", &[BANK]).unwrap_err();
    let on_root = fixture.workspace().set_standing_approval(
        fixture.vault,
        &pairing,
        StandingApproval {
            group: fixture.root,
            ends_at: None,
            shells: true,
        },
    );

    assert!(
        matches!(outside, AgentError::UnknownReference(_)),
        "{outside:?}"
    );
    assert_eq!(on_root, Err(AgentSettingsError::NotInPairingScope));
    assert!(fixture.asked_about().is_empty());
}

#[test]
fn narrowing_the_scope_removes_the_approvals_on_groups_it_no_longer_reaches() {
    let fixture = Fixture::new();
    fixture.approve(fixture.personal, None, false);
    fixture.approve(fixture.root, None, false);
    fixture.approve(fixture.ci, None, false);

    fixture.give(vec![fixture.dev]);
    let outside = fixture.run("gh", &[BANK]).unwrap_err();
    let in_dev = fixture.run("gh", &[GITHUB]).unwrap_err();
    let in_ci = fixture.run("gh", &[DEPLOY_KEY]);
    // Given back the Whole Vault, the approvals it lost don't come back with it.
    fixture.give(vec![fixture.root]);
    let widened = fixture.run("gh", &[BANK, GITHUB]).unwrap_err();

    assert!(
        matches!(outside, AgentError::UnknownReference(_)),
        "{outside:?}"
    );
    assert!(not_allowed(in_dev));
    assert!(in_ci.is_ok());
    assert!(not_allowed(widened));
    let settings = fixture.workspace().agent_settings(fixture.vault).unwrap();
    let left: Vec<GroupId> = settings
        .standing_approvals(&fixture.pairing())
        .map(StandingApprovalItem::group)
        .collect();
    assert_eq!(left, [fixture.ci]);
}

#[test]
fn an_approval_on_a_group_in_the_recycle_bin_outlasts_a_scope_change_and_answers_once_it_is_back() {
    let fixture = Fixture::new();
    fixture.approve(fixture.ci, None, false);
    fixture
        .workspace()
        .delete_group(fixture.vault, fixture.ci)
        .unwrap();

    // Out of its reach before and after, its approval isn't the scope change's to remove.
    fixture.give(vec![fixture.dev]);
    fixture
        .workspace()
        .move_group(fixture.vault, fixture.ci, fixture.dev)
        .unwrap();

    assert_eq!(
        fixture.run("gh", &[DEPLOY_KEY]).unwrap(),
        ["deploy key-value"]
    );
    assert!(fixture.asked_about().is_empty());
}

#[test]
fn an_approval_follows_its_group_when_it_moves_and_answers_only_while_it_is_in_scope() {
    let fixture = Fixture::new();
    fixture.give(vec![fixture.dev]);
    fixture.approve(fixture.ci, None, false);

    // Moved out of the scope, its Entries are unknown to the pairing.
    fixture
        .workspace()
        .move_group(fixture.vault, fixture.ci, fixture.personal)
        .unwrap();
    let moved_out = fixture.run("gh", &["Personal/CI/deploy key#password"]);
    // Moved back in, the approval answers for them again.
    fixture
        .workspace()
        .move_group(fixture.vault, fixture.ci, fixture.dev)
        .unwrap();
    let moved_back = fixture.run("gh", &[DEPLOY_KEY]);
    // In the Recycle Bin, they are out of every scope.
    fixture
        .workspace()
        .delete_group(fixture.vault, fixture.ci)
        .unwrap();
    let deleted = fixture.run("gh", &[DEPLOY_KEY]);

    assert!(matches!(moved_out, Err(AgentError::UnknownReference(_))));
    assert_eq!(moved_back.unwrap(), ["deploy key-value"]);
    assert!(matches!(deleted, Err(AgentError::UnknownReference(_))));
    assert!(fixture.asked_about().is_empty());
}

#[test]
fn an_approval_goes_only_on_a_group_the_pairing_reaches() {
    let fixture = Fixture::new();
    fixture.give(vec![fixture.dev]);
    let pairing = fixture.pairing();
    let outside = |group| {
        fixture.workspace().set_standing_approval(
            fixture.vault,
            &pairing,
            StandingApproval {
                group,
                ends_at: None,
                shells: false,
            },
        )
    };

    assert_eq!(
        outside(fixture.personal),
        Err(AgentSettingsError::NotInPairingScope)
    );
    assert_eq!(
        outside(fixture.root),
        Err(AgentSettingsError::NotInPairingScope)
    );
    fixture.approve(fixture.ci, None, false);
    let own = fixture
        .workspace()
        .agent_settings(fixture.vault)
        .unwrap()
        .pairing(&pairing)
        .unwrap()
        .group();
    fixture.approve(own, None, false);
    assert!(
        fixture
            .run("gh", &[DEPLOY_KEY, "Agents/claude/token#password"])
            .is_ok()
    );
}

#[test]
fn one_pairings_standing_approval_allows_nothing_for_another() {
    let fixture = Fixture::new();
    fixture.approve(fixture.root, None, true);
    let codex = fixture
        .workspace()
        .create_agent_pairing(fixture.vault, "codex", vec![fixture.root], false)
        .unwrap();
    let session = AgentSession::new(codex.pairing.id().clone(), fixture.audit.clone())
        .with_approver(fixture.approver.clone());

    let refused = session
        .handle(
            &*fixture.shared,
            AgentRequest::UseSecrets(UseSecrets {
                references: vec![GITHUB.to_owned()],
                command: vec!["gh".to_owned()],
            }),
        )
        .unwrap_err();

    assert!(not_allowed(refused));
}

#[test]
fn the_log_file_names_a_standing_approval_as_the_deciding_rule_and_never_a_value() {
    let fixture = Fixture::new();
    let log = fixture._file.audit_log();
    let session = AgentSession::new(fixture.pairing(), log);
    fixture.approve(fixture.dev, None, false);

    session
        .handle(
            &*fixture.shared,
            AgentRequest::UseSecrets(UseSecrets {
                references: vec![GITHUB.to_owned()],
                command: vec!["gh".to_owned()],
            }),
        )
        .unwrap();

    let file = std::fs::read_to_string(fixture._file.path.with_file_name("audit.log")).unwrap();
    assert!(
        file.contains(r#""decided_by":"standing_approval""#),
        "{file}"
    );
    assert!(!file.contains("GitHub-value"), "{file}");
}

//! How a Gateway pairing's resolve is decided (ADR 0016 "Gateways are pairings like any other",
//! #213 stories 31, 32, 37 and 38): by the one decision Agent pairings share, where every Group a
//! gateway is given, and its own subgroup, carries a Standing approval with no end date and no
//! shells box, and Always ask asks the Approver.
//!
//! Through `GatewaySession` (spec Seam 1): a gateway resolves what it reaches without a prompt,
//! whatever the Default agent policy, logged as decided by a Standing approval; a Group taken out
//! of its scope stops resolving at once; a resolve of an Entry marked Always ask asks the
//! Approver every time, hands out the value only on an allow, and is refused as `not_approved` on
//! a deny, an unanswered prompt or no Approver online, at once in that last case; it lets go of
//! the Workspace while it waits, and a lock, a revoke, the Entry leaving its reach or the gateway
//! going away meanwhile is answered as such and logged as an allow nobody got, when it happened;
//! an Entry hidden or out of scope is not found and never asked about. Standing approval items
//! stored for a gateway, which keefast never writes, change nothing. At most a few of one
//! gateway's resolves wait at once, and another gateway's still ask. The prompt shows the Entry
//! and the gateway's claim on one short line, without characters that hide or reorder text.
//!
//! Through the Vault (spec Seam 2): a gateway made before Standing approvals keeps resolving after
//! its Vault's always allow is migrated, on every copy and whichever Merges first, since nothing
//! is stored for its approvals; narrowing its scope and revoking it leave nothing a Merge with an
//! older copy could bring back.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use keefast_agent::approver::{ApproverAnswer, ApproverEvent};
use keefast_agent::gateway::{
    GATEWAY_APPROVAL_TIMEOUT, GatewayError, GatewaySession, Resolve, Unapproved, reference,
};
use keefast_agent::{
    AgentPairingId, AgentPrompt, AgentSettingsExt, Approval, ApproverHub, AuditAction,
    AuditOutcome, AuditRecord, AuditSink, CallOff, ClaimedFor, DecidingRule, DefaultAgentPolicy,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::{Clipboard, UnsavedLock, VaultId, Workspace};
use secrecy::{ExposeSecret, SecretString};
use support::{FakeApprover, FakeClock, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile};

const START: u64 = 1_900_000_000;
const MINUTE: Duration = Duration::from_secs(60);

/// The value of the login `title`.
fn value_of(title: &str) -> String {
    format!("{title}-secret-value-9f3k")
}

fn add_login(workspace: &mut Workspace, vault: VaultId, group: GroupId, title: &str) -> EntryId {
    let fields = EntryFields {
        title: title.to_owned(),
        username: "bot".to_owned(),
        password: SecretString::from(value_of(title)),
        url: format!("https://{}.example.com", title.to_lowercase()),
        ..EntryFields::default()
    };
    workspace.create_entry(vault, group, &fields).unwrap()
}

/// The Groups and Entries of the Vault every test starts from.
struct Layout {
    vault: VaultId,
    root: GroupId,
    /// `Logins`, outside the Agent group, given to `agentes`.
    logins: GroupId,
    /// `Logins/GitHub`.
    github: EntryId,
    /// `Logins/Shopping/Store`, in a subgroup of `Logins`.
    store: EntryId,
    /// `Bank`, in the root Group, which `agentes` doesn't reach.
    bank: EntryId,
    agentes: AgentPairingId,
    /// `Agents/agentes/Chat`, in its own subgroup.
    chat: EntryId,
    /// `Agents/claude/Deploy`, which only `claude` reaches.
    deploy: EntryId,
}

/// Makes the Vault: an Agent group, `Agents`; a Gateway pairing, `agentes`, given `Logins`; and
/// an Agent pairing, `claude`.
fn lay_out(workspace: &mut Workspace, vault: VaultId) -> Layout {
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let agents = workspace.create_group(vault, root, "Agents").unwrap();
    workspace.set_agent_group(vault, agents).unwrap();
    let logins = workspace.create_group(vault, root, "Logins").unwrap();
    let shopping = workspace.create_group(vault, logins, "Shopping").unwrap();
    let agentes = workspace
        .create_gateway_pairing(vault, "agentes", vec![logins], false)
        .unwrap();
    let claude = workspace
        .create_agent_pairing(vault, "claude", vec![], false)
        .unwrap();
    Layout {
        vault,
        root,
        logins,
        github: add_login(workspace, vault, logins, "GitHub"),
        store: add_login(workspace, vault, shopping, "Store"),
        bank: add_login(workspace, vault, root, "Bank"),
        chat: add_login(workspace, vault, agentes.pairing.group(), "Chat"),
        deploy: add_login(workspace, vault, claude.pairing.group(), "Deploy"),
        agentes: agentes.pairing.id().clone(),
    }
}

/// A [`Layout`] behind a [`SharedVault`], with a scripted Approver and an in-memory audit log.
struct Fixture {
    shared: Arc<SharedVault>,
    clock: Arc<FakeClock>,
    layout: Layout,
    audit: Arc<MemoryAudit>,
    approver: Arc<FakeApprover>,
    _file: VaultFile,
}

impl Fixture {
    fn new() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let clock = FakeClock::at_unix_seconds(START);
        let (mut workspace, vault) = file.open(&clock);
        let layout = lay_out(&mut workspace, vault);
        Self {
            shared: SharedVault::new(workspace, vault),
            clock,
            layout,
            audit: Arc::new(MemoryAudit::default()),
            approver: FakeApprover::answering([]),
            _file: file,
        }
    }

    fn gateway(&self) -> GatewaySession {
        let audit: Arc<dyn AuditSink> = self.audit.clone();
        GatewaySession::new(self.layout.agentes.clone(), audit).with_approver(self.approver.clone())
    }

    fn resolve_with(&self, entry: EntryId, request: &Resolve) -> Result<String, GatewayError> {
        self.gateway()
            .resolve(&*self.shared, &reference(entry), request)
            .map(|value| value.expose_secret().to_owned())
    }

    fn resolve(&self, entry: EntryId) -> Result<String, GatewayError> {
        self.resolve_with(entry, &password())
    }

    fn with_workspace<T>(&self, f: impl FnOnce(&mut Workspace, VaultId) -> T) -> T {
        f(&mut self.shared.workspace(), self.layout.vault)
    }

    fn mark(&self, entry: EntryId) {
        self.with_workspace(|workspace, vault| workspace.set_always_ask(vault, entry, true))
            .unwrap();
    }

    fn prompts(&self) -> Vec<AgentPrompt> {
        self.approver.prompts()
    }

    fn records(&self) -> Vec<AuditRecord> {
        self.audit.records()
    }

    /// The action, outcome, deciding rule and reason of each record so far.
    fn decided(
        &self,
    ) -> Vec<(
        AuditAction,
        AuditOutcome,
        Option<DecidingRule>,
        Option<String>,
    )> {
        self.records()
            .into_iter()
            .map(|record| {
                (
                    record.action,
                    record.outcome,
                    record.decided_by,
                    record.reason,
                )
            })
            .collect()
    }

    /// Runs `during` while the Approver is asked, as the user, or the host, might meanwhile.
    fn while_asked(&self, during: impl Fn(&mut Workspace, VaultId) + Send + 'static) {
        let shared = Arc::clone(&self.shared);
        self.approver.while_asked(move || {
            let mut workspace = shared.workspace();
            during(&mut workspace, shared.vault);
        });
    }
}

fn password() -> Resolve {
    serde_json::from_value(serde_json::json!({ "field": "password" })).unwrap()
}

type Decided = (
    AuditAction,
    AuditOutcome,
    Option<DecidingRule>,
    Option<String>,
);

fn resolved(by: DecidingRule, reason: Option<&str>) -> Decided {
    (
        AuditAction::Resolve,
        AuditOutcome::Allowed,
        Some(by),
        reason.map(str::to_owned),
    )
}

fn refused(by: Option<DecidingRule>, reason: &str) -> Decided {
    (
        AuditAction::Resolve,
        AuditOutcome::Denied,
        by,
        Some(reason.to_owned()),
    )
}

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read_text(&self) -> Option<String> {
        None
    }

    fn write_text(&mut self, _text: &str, _sensitive: bool) {}

    fn clear(&mut self) {}
}

#[test]
fn a_gateway_resolves_its_groups_entries_without_a_prompt_by_their_standing_approval_whatever_the_policy()
 {
    for policy in [DefaultAgentPolicy::Ask, DefaultAgentPolicy::Deny] {
        let fixture = Fixture::new();
        fixture
            .with_workspace(|workspace, vault| workspace.set_default_agent_policy(vault, policy))
            .unwrap();
        let layout = &fixture.layout;

        // Its own subgroup, a Group it was given anywhere in the Vault, and that Group's subgroup.
        for (entry, title) in [
            (layout.chat, "Chat"),
            (layout.github, "GitHub"),
            (layout.store, "Store"),
        ] {
            assert_eq!(fixture.resolve(entry), Ok(value_of(title)), "{policy:?}");
        }

        assert!(fixture.prompts().is_empty());
        assert_eq!(
            fixture.decided(),
            vec![resolved(DecidingRule::StandingApproval, None); 3]
        );
    }
}

#[test]
fn a_new_gateway_given_the_whole_vault_resolves_at_once_anything_but_the_recycle_bins() {
    let fixture = Fixture::new();
    let root = fixture.layout.root;
    let everything = fixture
        .with_workspace(|workspace, vault| {
            workspace.create_gateway_pairing(vault, "everything", vec![root], false)
        })
        .unwrap();
    let audit: Arc<dyn AuditSink> = fixture.audit.clone();
    let gateway = GatewaySession::new(everything.pairing.id().clone(), audit)
        .with_approver(fixture.approver.clone());
    let resolve = |entry| {
        gateway
            .resolve(&*fixture.shared, &reference(entry), &password())
            .map(|value| value.expose_secret().to_owned())
    };

    for (entry, title) in [
        (fixture.layout.bank, "Bank"),
        (fixture.layout.deploy, "Deploy"),
    ] {
        assert_eq!(resolve(entry), Ok(value_of(title)));
    }
    fixture
        .with_workspace(|workspace, vault| workspace.delete_entry(vault, fixture.layout.bank))
        .unwrap();
    assert_eq!(resolve(fixture.layout.bank), Err(GatewayError::NotFound));

    assert!(fixture.prompts().is_empty());
}

#[test]
fn a_group_taken_out_of_a_gateways_scope_stops_resolving_at_once() {
    let fixture = Fixture::new();
    let layout = &fixture.layout;
    assert_eq!(fixture.resolve(layout.github), Ok(value_of("GitHub")));

    fixture
        .with_workspace(|workspace, vault| {
            workspace.set_agent_pairing_access(vault, &layout.agentes, vec![], false)
        })
        .unwrap();

    assert_eq!(fixture.resolve(layout.github), Err(GatewayError::NotFound));
    assert_eq!(fixture.resolve(layout.store), Err(GatewayError::NotFound));
    // Its own subgroup still carries its approval.
    assert_eq!(fixture.resolve(layout.chat), Ok(value_of("Chat")));
    assert_eq!(
        fixture.decided()[1..3],
        [refused(None, "not found"), refused(None, "not found")]
    );
}

#[test]
fn resolving_an_always_ask_entry_asks_the_approver_and_its_allow_returns_the_value() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: true });
    let request: Resolve = serde_json::from_value(serde_json::json!({
        "field": "password",
        "for": { "agent": "deployer", "person": "ana", "run": "r-7" },
    }))
    .unwrap();

    let value = fixture.resolve_with(fixture.layout.github, &request);

    assert_eq!(value, Ok(value_of("GitHub")));
    let claim = ClaimedFor {
        agent: Some("deployer".to_owned()),
        person: Some("ana".to_owned()),
        run: Some("r-7".to_owned()),
    };
    assert_eq!(
        fixture.prompts(),
        [AgentPrompt {
            pairing: "agentes".to_owned(),
            entry_uuid: fixture.layout.github.to_hex(),
            entry_title: "GitHub".to_owned(),
            reference: "Logins/GitHub#password".to_owned(),
            program: "resolve".to_owned(),
            command: vec!["resolve".to_owned(), "Logins/GitHub#password".to_owned()],
            can_remember: false,
            host: None,
            reveal: false,
            always_ask: true,
            write: None,
            resolve: true,
            claimed_for: Some(claim.clone()),
        }]
    );
    assert_eq!(
        fixture.decided(),
        [resolved(
            DecidingRule::AlwaysAsk,
            Some("allowed once at a prompt")
        )]
    );
    assert_eq!(fixture.records()[0].claimed_for, Some(claim));
}

#[test]
fn a_deny_or_an_unanswered_prompt_returns_not_approved_and_no_part_of_the_value() {
    for (answer, unapproved, reason) in [
        (
            Approval::Deny { remember: true },
            Unapproved::Denied,
            "denied once at a prompt",
        ),
        (
            Approval::Unanswered,
            Unapproved::Unanswered,
            "nobody answered the prompt in time",
        ),
    ] {
        let fixture = Fixture::new();
        fixture.mark(fixture.layout.github);
        fixture.approver.answer(answer);

        let refusal = fixture.resolve(fixture.layout.github).unwrap_err();

        assert_eq!(refusal, GatewayError::NotApproved(unapproved));
        assert_eq!(refusal.code(), "not_approved");
        assert_eq!(
            fixture.decided(),
            [refused(Some(DecidingRule::AlwaysAsk), reason)]
        );
        let value = value_of("GitHub");
        let told = format!(
            "{refusal} {}",
            serde_json::to_string(&fixture.records()).unwrap()
        );
        assert!(!told.contains(&value[value.len() - 4..]), "{told}");
    }
}

#[test]
fn with_no_approver_online_a_resolve_of_an_always_ask_entry_is_refused_at_once() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    // A Headless host's hub with no Approver connected doesn't wait out its timeout.
    let audit: Arc<dyn AuditSink> = fixture.audit.clone();
    let gateway = GatewaySession::new(fixture.layout.agentes.clone(), audit)
        .with_approver(ApproverHub::with_timeout(Duration::from_secs(24 * 60 * 60)));

    let asked = Instant::now();
    let refusal = gateway
        .resolve(
            &*fixture.shared,
            &reference(fixture.layout.github),
            &password(),
        )
        .unwrap_err();

    assert!(asked.elapsed() < Duration::from_secs(10));
    assert_eq!(refusal, GatewayError::NotApproved(Unapproved::NoApprover));
    assert!(refusal.to_string().contains("no Approver"), "{refusal}");
    assert_eq!(
        fixture.decided(),
        [refused(Some(DecidingRule::AlwaysAsk), "no Approver to ask")]
    );
}

#[test]
fn two_resolves_of_an_always_ask_entry_each_ask() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: true });
    fixture.approver.answer(Approval::Deny { remember: true });

    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Ok(value_of("GitHub"))
    );
    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Err(GatewayError::NotApproved(Unapproved::Denied))
    );

    assert_eq!(fixture.prompts().len(), 2);
    // Neither answer was remembered: the Entry's other uses are unchanged.
    assert_eq!(fixture.resolve(fixture.layout.store), Ok(value_of("Store")));
}

#[test]
fn an_always_ask_entry_the_gateway_doesnt_reach_is_not_found_and_never_asked_about() {
    let fixture = Fixture::new();
    let layout = &fixture.layout;
    for entry in [layout.deploy, layout.bank, layout.github] {
        fixture.mark(entry);
    }
    fixture
        .with_workspace(|workspace, vault| {
            workspace.set_entry_hidden_from_agents(vault, layout.github, true)
        })
        .unwrap();
    fixture.approver.answer(Approval::Allow { remember: false });

    for entry in [layout.deploy, layout.bank, layout.github] {
        assert_eq!(fixture.resolve(entry), Err(GatewayError::NotFound));
    }

    assert!(fixture.prompts().is_empty());
    assert_eq!(fixture.decided(), vec![refused(None, "not found"); 3]);
}

#[test]
fn the_waiting_resolve_lets_go_of_the_workspace_while_the_user_is_asked() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    let free = Arc::new(AtomicBool::new(false));
    let shared = Arc::clone(&fixture.shared);
    let seen = Arc::clone(&free);
    fixture.approver.while_asked(move || {
        seen.store(shared.workspace.try_lock().is_ok(), Ordering::SeqCst);
    });

    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Ok(value_of("GitHub"))
    );
    assert!(free.load(Ordering::SeqCst), "the Workspace was held");
}

#[test]
fn a_lock_while_the_user_is_asked_answers_locked_and_hands_out_nothing() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    fixture.while_asked(|workspace, vault| {
        workspace.lock_vault(vault, &mut NoClipboard);
        workspace.answer_lock(vault, UnsavedLock::Discard);
    });

    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Err(GatewayError::Locked)
    );
    assert_eq!(
        fixture.decided(),
        [refused(
            Some(DecidingRule::AlwaysAsk),
            "allowed once at a prompt, but keefast was locked before the value was handed out"
        )]
    );
}

#[test]
fn a_revoke_while_the_user_is_asked_answers_unauthorized_and_hands_out_nothing() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    let agentes = fixture.layout.agentes.clone();
    fixture.while_asked(move |workspace, vault| {
        workspace.revoke_agent_pairing(vault, &agentes).unwrap();
    });

    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Err(GatewayError::Unauthorized)
    );
    assert_eq!(
        fixture.decided(),
        [refused(
            Some(DecidingRule::AlwaysAsk),
            "allowed once at a prompt, but the pairing was revoked before the value was handed out"
        )]
    );
}

#[test]
fn an_entry_leaving_the_gateways_reach_while_the_user_is_asked_is_not_found_and_logged_as_allowed_for_nobody()
 {
    const LEFT: &str = "allowed once at a prompt, but the Entry had left the pairing's reach (hidden, \
                        moved, recycled or out of its scope) before the value was handed out";
    for how in ["hidden", "taken out of scope", "moved", "recycled"] {
        let fixture = Fixture::new();
        fixture.mark(fixture.layout.github);
        fixture.approver.answer(Approval::Allow { remember: false });
        let (github, agentes, root) = (
            fixture.layout.github,
            fixture.layout.agentes.clone(),
            fixture.layout.root,
        );
        let clock = Arc::clone(&fixture.clock);
        fixture.while_asked(move |workspace, vault| {
            clock.advance(MINUTE);
            match how {
                "hidden" => workspace
                    .set_entry_hidden_from_agents(vault, github, true)
                    .unwrap(),
                "taken out of scope" => workspace
                    .set_agent_pairing_access(vault, &agentes, vec![], false)
                    .unwrap(),
                "moved" => workspace.move_entry(vault, github, root).unwrap(),
                _ => workspace.delete_entry(vault, github).unwrap(),
            }
        });

        assert_eq!(
            fixture.resolve(fixture.layout.github),
            Err(GatewayError::NotFound),
            "{how}"
        );
        assert_eq!(
            fixture.decided(),
            [refused(Some(DecidingRule::AlwaysAsk), LEFT)],
            "{how}"
        );
        let record = &fixture.records()[0];
        assert_eq!(
            record.time,
            START as i64 + 60,
            "{how}: logged when it happened"
        );
        assert_eq!(
            record.entry.as_ref().map(|entry| entry.uuid.clone()),
            Some(github.to_hex()),
            "{how}"
        );
    }
}

#[test]
fn a_revoke_while_the_user_is_asked_is_logged_when_it_happened() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    let agentes = fixture.layout.agentes.clone();
    let clock = Arc::clone(&fixture.clock);
    fixture.while_asked(move |workspace, vault| {
        clock.advance(MINUTE);
        workspace.revoke_agent_pairing(vault, &agentes).unwrap();
    });

    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Err(GatewayError::Unauthorized)
    );
    assert_eq!(fixture.records()[0].time, START as i64 + 60);
}

#[test]
fn a_password_changed_while_the_user_is_asked_hands_out_the_new_one() {
    // The user allows the Entry, not a value: the allow hands out what the Entry holds once
    // they have answered, as a use of it would.
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    let github = fixture.layout.github;
    fixture.while_asked(move |workspace, vault| {
        let fields = EntryFields {
            title: "GitHub".to_owned(),
            username: "bot".to_owned(),
            password: SecretString::from("rotated-while-asked".to_owned()),
            url: "https://github.example.com".to_owned(),
            ..EntryFields::default()
        };
        workspace.update_entry(vault, github, &fields).unwrap();
    });

    assert_eq!(
        fixture.resolve(fixture.layout.github),
        Ok("rotated-while-asked".to_owned())
    );
}

#[test]
fn a_gateway_that_goes_away_as_the_user_allows_gets_nothing_and_the_allow_is_logged_as_for_nobody()
{
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    let call_off = CallOff::new();
    let hung_up = call_off.clone();
    // The gateway's connection closes as the user answers.
    fixture.approver.while_asked(move || hung_up.call_off());

    let refusal = fixture
        .gateway()
        .resolve_until(
            &*fixture.shared,
            &reference(fixture.layout.github),
            &password(),
            &call_off,
        )
        .unwrap_err();

    assert_eq!(refusal, GatewayError::NotApproved(Unapproved::Withdrawn));
    assert_eq!(
        fixture.decided(),
        [refused(
            Some(DecidingRule::AlwaysAsk),
            "allowed once at a prompt, but the gateway went away before the value was handed out"
        )]
    );
}

#[test]
fn a_gateway_that_went_away_before_it_was_asked_shows_nobody_a_prompt() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    fixture.approver.answer(Approval::Allow { remember: false });
    let call_off = CallOff::new();
    call_off.call_off();

    let refusal = fixture
        .gateway()
        .resolve_until(
            &*fixture.shared,
            &reference(fixture.layout.github),
            &password(),
            &call_off,
        )
        .unwrap_err();

    assert_eq!(refusal, GatewayError::NotApproved(Unapproved::Withdrawn));
    assert!(fixture.prompts().is_empty());
    assert_eq!(
        fixture.decided(),
        [refused(
            Some(DecidingRule::AlwaysAsk),
            "the gateway went away before anyone answered: the prompt was withdrawn"
        )]
    );
}

#[test]
fn standing_approval_items_stored_for_a_gateway_change_nothing() {
    // keefast never stores a gateway's Standing approvals; items another program or a damaged
    // copy left for one are not read, whether ended, with the shells box, unreadable or empty.
    let stored = [
        serde_json::json!({ "ends_at": START as i64 - 60, "shells": false }).to_string(),
        serde_json::json!({ "ends_at": null, "shells": true }).to_string(),
        "not json".to_owned(),
        String::new(),
    ];
    for value in stored {
        let fixture = Fixture::new();
        let layout = &fixture.layout;
        fixture.with_workspace(|workspace, vault| {
            let own = workspace
                .agent_settings(vault)
                .unwrap()
                .pairing(&layout.agentes)
                .unwrap()
                .group();
            let items: Vec<(String, String)> = [layout.root, layout.logins, own]
                .iter()
                .map(|group| {
                    (
                        format!(
                            "keefast_AGENT_STANDING_{}_{}",
                            layout.agentes.as_str(),
                            group.to_hex()
                        ),
                        value.clone(),
                    )
                })
                .collect();
            workspace.set_vault_custom_data(vault, &items).unwrap();
        });

        for (entry, title) in [
            (layout.github, "GitHub"),
            (layout.store, "Store"),
            (layout.chat, "Chat"),
        ] {
            assert_eq!(fixture.resolve(entry), Ok(value_of(title)), "{value}");
        }
        assert_eq!(fixture.resolve(layout.bank), Err(GatewayError::NotFound));
        assert!(fixture.prompts().is_empty());
        assert_eq!(
            fixture.decided()[..3],
            vec![resolved(DecidingRule::StandingApproval, None); 3][..],
            "{value}"
        );
    }
}

/// An Approver connected to a hub, as a desktop keefast is: the prompts it was shown, by id.
fn connected(
    hub: &Arc<ApproverHub>,
) -> (
    keefast_agent::approver::ApproverConnection,
    mpsc::Receiver<(String, AgentPrompt, u32)>,
) {
    let (send, shown) = mpsc::channel();
    let send = std::sync::Mutex::new(send);
    let connection = hub.connect(move |event| {
        if let ApproverEvent::Prompt {
            id,
            seconds_left,
            prompt,
        } = event
        {
            let _ = send
                .lock()
                .unwrap()
                .send((id.clone(), prompt.clone(), *seconds_left));
        }
    });
    (connection, shown)
}

#[test]
fn only_a_few_of_one_gateways_resolves_wait_at_once_and_another_gateways_still_ask() {
    let fixture = Fixture::new();
    fixture.mark(fixture.layout.github);
    let logins = fixture.layout.logins;
    let other = fixture
        .with_workspace(|workspace, vault| {
            workspace.create_gateway_pairing(vault, "other", vec![logins], false)
        })
        .unwrap();
    let hub = ApproverHub::with_timeout(Duration::from_secs(24 * 60 * 60));
    let (_laptop, shown) = connected(&hub);
    let session = |pairing: &AgentPairingId| {
        let audit: Arc<dyn AuditSink> = fixture.audit.clone();
        GatewaySession::new(pairing.clone(), audit).with_approver(hub.clone())
    };
    let resolving = |gateway: GatewaySession| {
        let shared = Arc::clone(&fixture.shared);
        let github = reference(fixture.layout.github);
        std::thread::spawn(move || {
            gateway
                .resolve(&*shared, &github, &password())
                .map(|value| value.expose_secret().to_owned())
        })
    };

    // Four, the limit the docs and the decision on #262 state, written out rather than as the
    // constant, so that changing it fails here.
    let waiting: Vec<_> = (0..4)
        .map(|_| resolving(session(&fixture.layout.agentes)))
        .collect();
    let mut prompts: Vec<_> = (0..4)
        .map(|_| shown.recv_timeout(Duration::from_secs(10)).unwrap())
        .collect();
    // Past the cap, a resolve that would ask is refused at once, and nobody is shown it.
    for _ in 0..2 {
        let asked = Instant::now();
        assert_eq!(
            resolving(session(&fixture.layout.agentes)).join().unwrap(),
            Err(GatewayError::NotApproved(Unapproved::TooManyWaiting))
        );
        assert!(asked.elapsed() < Duration::from_secs(5));
    }
    // Another gateway's resolve still asks, and the first's unmarked Entries still resolve.
    let others = resolving(session(other.pairing.id()));
    prompts.push(shown.recv_timeout(Duration::from_secs(10)).unwrap());
    assert_eq!(fixture.resolve(fixture.layout.store), Ok(value_of("Store")));
    assert!(
        shown.try_recv().is_err(),
        "only the waiting resolves were shown"
    );

    for (id, prompt, seconds_left) in &prompts {
        assert!(*seconds_left <= GATEWAY_APPROVAL_TIMEOUT.as_secs() as u32);
        let allow = prompt.pairing == "agentes";
        hub.answer(
            id,
            ApproverAnswer {
                allow,
                remember: false,
            },
        )
        .unwrap();
    }
    for resolve in waiting {
        assert_eq!(resolve.join().unwrap(), Ok(value_of("GitHub")));
    }
    assert_eq!(
        others.join().unwrap(),
        Err(GatewayError::NotApproved(Unapproved::Denied))
    );
    let too_many = fixture
        .records()
        .into_iter()
        .filter(|record| {
            record.reason.as_deref()
                == Some("not asked: too many of the pairing's resolves were waiting for an answer")
        })
        .count();
    assert_eq!(too_many, 2);
}

#[test]
fn a_resolves_prompt_shows_the_entry_and_the_claim_on_one_short_line_without_hidden_characters() {
    let fixture = Fixture::new();
    let logins = fixture.layout.logins;
    let title = format!("Pay\u{202e}lap\nnext\u{200b} line {}", "x".repeat(200));
    let fields = EntryFields {
        title: title.clone(),
        password: SecretString::from(value_of("Pay")),
        url: "https://pay.example.com".to_owned(),
        ..EntryFields::default()
    };
    let entry = fixture
        .with_workspace(|workspace, vault| workspace.create_entry(vault, logins, &fields))
        .unwrap();
    fixture.mark(entry);
    fixture.approver.answer(Approval::Deny { remember: false });
    let padded = format!("{}\u{202e}\u{2066}deployer\u{200b}", " ".repeat(10));
    let request: Resolve = serde_json::from_value(serde_json::json!({
        "field": "password",
        "for": { "agent": padded, "person": "ana\u{202e}\nmallory", "run": "r\u{feff}-7" },
    }))
    .unwrap();

    let refusal = fixture.resolve_with(entry, &request);
    assert_eq!(refusal, Err(GatewayError::NotApproved(Unapproved::Denied)));

    let prompt = &fixture.prompts()[0];
    let shown = [
        prompt.entry_title.as_str(),
        prompt.reference.as_str(),
        prompt.command[1].as_str(),
    ];
    for text in shown {
        assert!(!text.contains(['\n', '\u{202e}', '\u{200b}']), "{text:?}");
    }
    assert!(
        prompt.entry_title.starts_with("Paylap next line xx"),
        "{:?}",
        prompt.entry_title
    );
    assert_eq!(prompt.entry_title.chars().count(), 64);
    assert!(prompt.entry_title.ends_with('…'));
    assert!(prompt.reference.chars().count() <= 128);
    assert!(
        prompt.reference.starts_with("Logins/Paylap next line"),
        "{:?}",
        prompt.reference
    );
    let claim = prompt.claimed_for.as_ref().unwrap();
    assert_eq!(claim.agent.as_deref(), Some("          deployer"));
    assert_eq!(claim.person.as_deref(), Some("ana mallory"));
    assert_eq!(claim.run.as_deref(), Some("r-7"));
    // The log names the Entry by its whole title, and the claim as it was shown.
    let record = &fixture.records()[0];
    assert_eq!(record.entry.as_ref().unwrap().title, title);
    assert_eq!(record.claimed_for.as_ref(), Some(claim));
}

/// A Vault file laid out as [`Layout`], saved, and the clock its copies are opened with.
struct Saved {
    file: VaultFile,
    clock: Arc<FakeClock>,
    layout: Layout,
}

impl Saved {
    fn new() -> Self {
        let clock = FakeClock::at_unix_seconds(START);
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&clock);
        let layout = lay_out(&mut workspace, vault);
        workspace.save_vault(vault).unwrap();
        Self {
            file,
            clock,
            layout,
        }
    }

    fn open(&self) -> (Workspace, VaultId) {
        self.file.open(&self.clock)
    }
}

/// What `pairing` gets resolving `entry` in `shared`, with nobody to ask, and what is logged.
fn resolve_in(
    shared: &SharedVault,
    pairing: &AgentPairingId,
    entry: EntryId,
) -> (Result<String, GatewayError>, Vec<AuditRecord>) {
    let audit = Arc::new(MemoryAudit::default());
    let sink: Arc<dyn AuditSink> = audit.clone();
    let resolved = GatewaySession::new(pairing.clone(), sink)
        .resolve(shared, &reference(entry), &password())
        .map(|value| value.expose_secret().to_owned());
    (resolved, audit.records())
}

/// Sets the Default agent policy to always allow, as an older keefast stored it.
fn set_always_allow(workspace: &mut Workspace, vault: VaultId) {
    workspace
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_DEFAULT_AGENT_POLICY".to_owned(),
                "allow".to_owned(),
            )],
        )
        .unwrap();
}

#[test]
fn a_gateway_made_before_standing_approvals_keeps_resolving_on_every_copy_once_always_allow_is_migrated()
 {
    for migrated_copy_saves_first in [true, false] {
        let saved = Saved::new();
        let (mut older, vault) = saved.open();
        set_always_allow(&mut older, vault);
        older.save_vault(vault).unwrap();
        let (mut desktop, desktop_vault) = saved.open();
        let (mut host, host_vault) = saved.open();

        saved.clock.advance(MINUTE);
        assert!(host.migrate_always_allow(host_vault).unwrap());
        desktop.migrate_always_allow(desktop_vault).unwrap();
        let root = saved.layout.root;
        desktop.create_group(desktop_vault, root, "Ops").unwrap();
        if migrated_copy_saves_first {
            host.save_vault(host_vault).unwrap();
            desktop.save_vault(desktop_vault).unwrap();
        } else {
            desktop.save_vault(desktop_vault).unwrap();
            host.save_vault(host_vault).unwrap();
        }

        for (workspace, vault) in [saved.open(), (desktop, desktop_vault), (host, host_vault)] {
            let settings = workspace.agent_settings(vault).unwrap();
            assert_eq!(settings.default_agent_policy(), DefaultAgentPolicy::Ask);
            // Nothing is stored for a gateway's Standing approvals, so nothing can Merge apart.
            assert_eq!(
                settings.standing_approvals(&saved.layout.agentes).count(),
                0
            );
            let shared = SharedVault::new(workspace, vault);
            let (value, records) = resolve_in(&shared, &saved.layout.agentes, saved.layout.store);
            assert_eq!(value, Ok(value_of("Store")));
            assert_eq!(records[0].decided_by, Some(DecidingRule::StandingApproval));
        }
    }
}

#[test]
fn a_narrowed_scope_and_a_revoke_stay_so_through_a_merge_with_a_copy_from_before() {
    let saved = Saved::new();
    let (mut older, older_vault) = saved.open();
    let (mut desktop, vault) = saved.open();
    let other = desktop
        .create_gateway_pairing(vault, "other", vec![saved.layout.logins], false)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let (mut before, before_vault) = saved.open();

    saved.clock.advance(MINUTE);
    desktop
        .set_agent_pairing_access(vault, &saved.layout.agentes, vec![], false)
        .unwrap();
    desktop
        .revoke_agent_pairing(vault, other.pairing.id())
        .unwrap();
    desktop.save_vault(vault).unwrap();
    // Copies read before both changes save after them.
    saved.clock.advance(MINUTE);
    older
        .set_default_agent_policy(older_vault, DefaultAgentPolicy::Deny)
        .unwrap();
    older.save_vault(older_vault).unwrap();
    before
        .create_group(before_vault, saved.layout.root, "Ops")
        .unwrap();
    before.save_vault(before_vault).unwrap();

    let (workspace, vault) = saved.open();
    let settings = workspace.agent_settings(vault).unwrap();
    assert!(settings.pairing(other.pairing.id()).is_none());
    assert_eq!(settings.standing_approvals(other.pairing.id()).count(), 0);
    let shared = SharedVault::new(workspace, vault);
    let github = saved.layout.github;
    let revoked = resolve_in(&shared, other.pairing.id(), github).0;
    let narrowed = resolve_in(&shared, &saved.layout.agentes, github).0;
    assert_eq!(revoked, Err(GatewayError::Unauthorized));
    assert_eq!(narrowed, Err(GatewayError::NotFound));
}

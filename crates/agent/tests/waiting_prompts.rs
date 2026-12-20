//! Prompts waiting for one Agent pairing (#262): at most [`MAX_WAITING_PROMPTS`] of a pairing's
//! prompts wait for the user at once, as for a Gateway pairing. Past that, a `run`, an
//! `http_request`, a `reveal_secret` or a write that would ask is refused at once, saying so,
//! logged, and shown to nobody; once the user answers one, the pairing asks again. Another
//! pairing's prompts, and uses a Standing approval allows without asking, are untouched.
//!
//! The Approver is a hub with a desktop connected, as on a Headless host or in the desktop app,
//! whose prompts wait until the test answers them, never for its timeout.

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use keefast_agent::approver::{ApproverAnswer, ApproverConnection, ApproverEvent};
use keefast_agent::http::HttpRequest;
use keefast_agent::{
    AgentError, AgentPairingId, AgentPrompt, AgentRequest, AgentSession, AgentSettingsExt,
    ApproverHub, AuditAction, AuditOutcome, AuditSink, DecidingRule, MAX_WAITING_PROMPTS,
    StandingApproval, StandingApprovalsExt, StoreSecret, UseSecrets,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::{VaultId, Workspace};
use secrecy::SecretString;
use support::{FakeClock, FakeNetwork, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile};
use zeroize::Zeroizing;

const GITHUB: &str = "ghp_the-github-token-value";
const NPM: &str = "npm_the-npm-token-value";
const CODEX: &str = "the-codex-token-value";

/// What the logged refusal says.
const NOT_ASKED: &str = "not asked: too many of the pairing's prompts were waiting for an answer";

/// A Vault whose Agent pairing `claude`, which may create Entries, has `GitHub` and `npm` in its
/// own subgroup, under a Standing approval; `GitHub` is marked Always ask and "Agents may
/// reveal", and may go to api.github.com, so every use of it asks. Its pairing `codex` has
/// `codex token`, marked Always ask. Prompts go to a hub with one desktop connected.
struct Fixture {
    shared: Arc<SharedVault>,
    claude: AgentPairingId,
    codex: AgentPairingId,
    /// claude's `GitHub`.
    github: EntryId,
    hub: Arc<ApproverHub>,
    /// The prompts the desktop was shown, by id, in order.
    shown: mpsc::Receiver<(String, AgentPrompt)>,
    _desktop: ApproverConnection,
    audit: Arc<MemoryAudit>,
    network: Arc<FakeNetwork>,
    _file: VaultFile,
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
        let claude_group = claude.pairing.group();
        let github = add(&mut workspace, vault, claude_group, "GitHub", GITHUB);
        add(&mut workspace, vault, claude_group, "npm", NPM);
        workspace
            .set_agent_allowed_hosts(vault, github, &["api.github.com".to_owned()])
            .unwrap();
        workspace
            .set_agents_may_reveal(vault, github, true)
            .unwrap();
        workspace.set_always_ask(vault, github, true).unwrap();
        workspace
            .set_standing_approval(
                vault,
                claude.pairing.id(),
                StandingApproval {
                    group: claude_group,
                    ends_at: None,
                    shells: false,
                },
            )
            .unwrap();
        let codex = workspace
            .create_agent_pairing(vault, "codex", vec![], false)
            .unwrap();
        let codex_token = add(
            &mut workspace,
            vault,
            codex.pairing.group(),
            "codex token",
            CODEX,
        );
        workspace.set_always_ask(vault, codex_token, true).unwrap();

        let network = FakeNetwork::new();
        network.resolves("api.github.com", &["140.82.112.6"]);
        network.answers("https://api.github.com/user", 200, &[], b"{}");
        // The hub's own timeout is a day, so an Agent's prompt waits the minute its use asks for
        // (ask_as takes the shorter), far longer than these tests: each is answered by the test,
        // or refused before it is asked.
        let hub = ApproverHub::with_timeout(Duration::from_secs(24 * 60 * 60));
        let (send, shown) = mpsc::channel();
        let send = std::sync::Mutex::new(send);
        let desktop = hub.connect(move |event| {
            if let ApproverEvent::Prompt { id, prompt, .. }
            | ApproverEvent::WritePrompt { id, prompt, .. } = event
            {
                let _ = send.lock().unwrap().send((id.clone(), prompt.clone()));
            }
        });
        Self {
            shared: SharedVault::new(workspace, vault),
            claude: claude.pairing.id().clone(),
            codex: codex.pairing.id().clone(),
            github,
            hub,
            shown,
            _desktop: desktop,
            audit: Arc::new(MemoryAudit::default()),
            network,
            _file: file,
        }
    }

    fn session(&self, pairing: &AgentPairingId) -> AgentSession {
        let audit: Arc<dyn AuditSink> = self.audit.clone();
        AgentSession::new(pairing.clone(), audit)
            .with_approver(self.hub.clone())
            .with_transport(self.network.clone())
    }

    /// `pairing`'s `request`, on a thread of its own, as each Agent call has one on a host.
    fn handling(
        &self,
        pairing: &AgentPairingId,
        request: AgentRequest,
    ) -> mpsc::Receiver<Result<(), AgentError>> {
        let session = self.session(pairing);
        let shared = Arc::clone(&self.shared);
        let (send, answered) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(session.handle(&*shared, request).map(drop));
        });
        answered
    }

    /// claude's `run` of `gh` with `GitHub`, which asks, left waiting for the user.
    fn waiting_run(&self) -> mpsc::Receiver<Result<(), AgentError>> {
        self.handling(&self.claude, run("Agents/claude/GitHub#password"))
    }

    /// The next prompt the desktop is shown.
    fn next_prompt(&self) -> (String, AgentPrompt) {
        self.shown
            .recv_timeout(Duration::from_secs(10))
            .expect("a prompt within 10 s")
    }

    /// claude's `run`s that wait for the user, as many as may: and their prompts' ids.
    fn fill(&self) -> (Vec<mpsc::Receiver<Result<(), AgentError>>>, Vec<String>) {
        let runs: Vec<_> = (0..MAX_WAITING_PROMPTS)
            .map(|_| self.waiting_run())
            .collect();
        let ids = (0..MAX_WAITING_PROMPTS)
            .map(|_| self.next_prompt().0)
            .collect();
        (runs, ids)
    }

    fn allow(&self, id: &str) {
        self.hub
            .answer(
                id,
                ApproverAnswer {
                    allow: true,
                    remember: false,
                },
            )
            .unwrap();
    }

    /// claude's `GitHub`'s password now.
    fn github_password(&self) -> String {
        use secrecy::ExposeSecret;
        let workspace = self.shared.workspace();
        let vault = workspace.readable_vault(self.shared.vault).unwrap().vault();
        let entry = vault
            .root()
            .all_entries()
            .find(|entry| entry.id() == self.github)
            .unwrap();
        entry.password().expose_secret().to_owned()
    }
}

fn add(
    workspace: &mut Workspace,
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

fn run(reference: &str) -> AgentRequest {
    AgentRequest::UseSecrets(UseSecrets {
        references: vec![reference.to_owned()],
        command: vec!["gh".to_owned(), "auth".to_owned(), "status".to_owned()],
    })
}

fn http() -> AgentRequest {
    AgentRequest::Http(HttpRequest {
        method: "GET".to_owned(),
        url: "https://api.github.com/user".to_owned(),
        headers: BTreeMap::from([(
            "Authorization".to_owned(),
            "Bearer {{secret:Agents/claude/GitHub#password}}".to_owned(),
        )]),
        ..HttpRequest::default()
    })
}

fn reveal() -> AgentRequest {
    AgentRequest::Reveal("Agents/claude/GitHub#password".to_owned())
}

fn store() -> AgentRequest {
    AgentRequest::Store(StoreSecret::new(
        "Agents/claude/GitHub#password".to_owned(),
        Zeroizing::new("ghp_a-new-value".to_owned()),
    ))
}

/// What `answered` comes to within 10 seconds: a use refused at once comes well before.
fn answer_of(answered: &mpsc::Receiver<Result<(), AgentError>>) -> Result<(), AgentError> {
    answered
        .recv_timeout(Duration::from_secs(10))
        .expect("an answer at once, not a wait for the user")
}

#[test]
fn with_four_of_a_pairings_prompts_waiting_each_use_that_would_ask_is_refused_at_once() {
    let fixture = Fixture::new();
    let (runs, ids) = fixture.fill();

    let refusals: Vec<(AuditAction, Result<(), AgentError>)> = [
        (AuditAction::Use, run("Agents/claude/GitHub#password")),
        (AuditAction::HttpRequest, http()),
        (AuditAction::Reveal, reveal()),
        (AuditAction::Store, store()),
    ]
    .into_iter()
    .map(|(action, request)| {
        (
            action,
            answer_of(&fixture.handling(&fixture.claude, request)),
        )
    })
    .collect();

    for (action, refusal) in &refusals {
        let Err(error @ AgentError::TooManyWaiting(reference)) = refusal else {
            panic!("{action}: {refusal:?}");
        };
        assert!(
            reference.starts_with("Agents/claude/GitHub"),
            "{action}: {reference}"
        );
        let message = error.to_string();
        assert!(
            message.contains("too many of this Agent pairing's prompts already wait"),
            "{message}"
        );
        assert!(
            message.contains("try again later, once they have answered"),
            "{message}"
        );
    }
    assert!(
        fixture.shown.try_recv().is_err(),
        "no prompt past the four was shown"
    );
    assert_eq!(fixture.github_password(), GITHUB, "nothing was written");
    let logged: Vec<(AuditAction, AuditOutcome, Option<DecidingRule>)> = fixture
        .audit
        .records()
        .into_iter()
        .filter(|record| record.reason.as_deref() == Some(NOT_ASKED))
        .map(|record| (record.action, record.outcome, record.decided_by))
        .collect();
    // A reveal asks by its own rule, whatever the Entry's mark.
    let denied = |action, rule| (action, AuditOutcome::Denied, Some(rule));
    assert_eq!(
        logged,
        [
            denied(AuditAction::Use, DecidingRule::AlwaysAsk),
            denied(AuditAction::HttpRequest, DecidingRule::AlwaysAsk),
            denied(AuditAction::Reveal, DecidingRule::Prompt),
            denied(AuditAction::Store, DecidingRule::AlwaysAsk),
        ],
        "each refusal is logged, by the rule it would have asked under"
    );

    for id in &ids {
        fixture.allow(id);
    }
    for run in &runs {
        assert_eq!(answer_of(run), Ok(()));
    }
}

#[test]
fn four_of_an_agent_pairings_prompts_wait_at_once_and_the_fifth_use_is_refused() {
    let fixture = Fixture::new();

    // The limit the docs and the decision on #262 state, written out rather than as the
    // constant, so that changing it fails here.
    let runs: Vec<_> = (0..4).map(|_| fixture.waiting_run()).collect();
    let ids: Vec<String> = (0..4).map(|_| fixture.next_prompt().0).collect();
    let fifth = answer_of(&fixture.waiting_run());

    assert!(
        matches!(fifth, Err(AgentError::TooManyWaiting(_))),
        "{fifth:?}"
    );
    for id in &ids {
        fixture.allow(id);
    }
    for run in &runs {
        assert_eq!(answer_of(run), Ok(()));
    }
}

#[test]
fn once_the_user_answers_one_of_the_four_the_pairing_asks_again() {
    let fixture = Fixture::new();
    let (runs, ids) = fixture.fill();
    assert!(matches!(
        answer_of(&fixture.waiting_run()),
        Err(AgentError::TooManyWaiting(_))
    ));

    // An answer takes its prompt off the waiting ones at once, whichever run it lets through.
    fixture.allow(&ids[0]);
    let again = fixture.waiting_run();
    let (id, prompt) = fixture.next_prompt();

    assert_eq!(prompt.pairing, "claude");
    fixture.allow(&id);
    assert_eq!(answer_of(&again), Ok(()));
    for id in &ids[1..] {
        fixture.allow(id);
    }
    for run in &runs {
        assert_eq!(answer_of(run), Ok(()));
    }
}

#[test]
fn another_pairing_still_asks_and_a_standing_approval_still_allows_while_four_wait() {
    let fixture = Fixture::new();
    let (runs, ids) = fixture.fill();

    let codex = fixture.handling(&fixture.codex, run("Agents/codex/codex token#password"));
    let (codex_id, codex_prompt) = fixture.next_prompt();
    let npm = answer_of(&fixture.handling(&fixture.claude, run("Agents/claude/npm#password")));

    assert_eq!(codex_prompt.pairing, "codex");
    assert_eq!(
        npm,
        Ok(()),
        "a Standing approval allows npm without a prompt"
    );
    assert!(fixture.shown.try_recv().is_err(), "npm wasn't asked about");
    fixture.allow(&codex_id);
    assert_eq!(answer_of(&codex), Ok(()));
    for id in &ids {
        fixture.allow(id);
    }
    for run in &runs {
        assert_eq!(answer_of(run), Ok(()));
    }
}

//! Unattended work against a Headless host (ADR 0016 "Remote unattended work goes through a
//! Headless host"; spec Seam 3): `keefast-agent run`'s client, reaching `keefast-agent serve`
//! in-process with no Approver online, gets the values a Standing approval in the Vault file
//! covers without anyone being asked, and is refused at once for one no approval covers. An
//! approval given on a desktop reaches the host through the Vault file.

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use keefast_agent::host::{HeadlessHost, HostConfig};
use keefast_agent::listen::Listen;
use keefast_agent::run::Connection;
use keefast_agent::serve::McpEndpoint;
use keefast_agent::{
    AgentPairingId, AgentSettingsExt, AuditOutcome, DecidingRule, StandingApproval,
    StandingApprovalsExt, UseSecrets,
};
use keefast_core::{EntryFields, GroupId};
use keefast_workspace::{LocalStorage, UnlockSecrets, Workspace};
use secrecy::SecretString;
use support::{FakeClock, FakeSecretStore, KEEPASSXC_KDBX4, PASSWORD, VaultFile};
use zeroize::Zeroizing;

const DEPLOY: &str = "Dev/CI/deploy key#password";
const BANK: &str = "Personal/bank#password";

/// A Headless host serving a Vault whose Agent pairing `claude` reaches the Whole Vault, with
/// no Approver paired.
struct Served {
    host: Arc<HeadlessHost>,
    endpoint: McpEndpoint,
    token: String,
    // Read only by the test of a Merge, which needs the Headless host's file watching (unix).
    #[cfg_attr(not(unix), allow(dead_code))]
    pairing: AgentPairingId,
    #[cfg_attr(not(unix), allow(dead_code))]
    dev: GroupId,
    #[cfg_attr(not(unix), allow(dead_code))]
    file: VaultFile,
}

impl Served {
    /// Serves a Vault file holding `Dev/CI/deploy key` and `Personal/bank`, where `claude` has
    /// a Standing approval on `Dev` if `approved`.
    async fn start(approved: bool) -> Self {
        support::install_tls_provider();
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        let ci = workspace.create_group(vault, dev, "CI").unwrap();
        let personal = workspace.create_group(vault, root, "Personal").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![root], false)
            .unwrap();
        for (group, title) in [(ci, "deploy key"), (personal, "bank")] {
            let fields = EntryFields {
                title: title.to_owned(),
                password: SecretString::from(format!("{title}-secret-value")),
                ..EntryFields::default()
            };
            workspace.create_entry(vault, group, &fields).unwrap();
        }
        if approved {
            workspace
                .set_standing_approval(vault, claude.pairing.id(), on(dev))
                .unwrap();
        }
        workspace.save_vault(vault).unwrap();
        drop(workspace);

        let (host, _) = HeadlessHost::start(
            Workspace::new(Arc::new(LocalStorage)),
            HostConfig {
                location: file.location(),
                unattended: None,
                secret_store: Arc::new(FakeSecretStore::default()),
                audit_log: file.audit_log(),
                approvers: keefast_agent::ApproverHub::new(),
                approver_credentials: keefast_agent::ApproverCredentials::in_memory(),
                oauth: keefast_agent::oauth::OAuthServer::in_memory(),
                pairing_requests: true,
            },
        );
        let listen = Listen::new("127.0.0.1:0", None, None).unwrap();
        let endpoint = McpEndpoint::start(Arc::clone(&host), &listen)
            .await
            .unwrap();
        let unlocking = Arc::clone(&host);
        tokio::task::spawn_blocking(move || {
            unlocking.unlock(UnlockSecrets::password(PASSWORD)).unwrap()
        })
        .await
        .unwrap();
        Self {
            host,
            endpoint,
            token: claude.token.to_string(),
            pairing: claude.pairing.id().clone(),
            dev,
            file,
        }
    }

    /// `keefast-agent run -- deploy.sh`'s request for `references`, as its client sends it:
    /// the values, or the host's refusal, and how long it took.
    fn run(&self, references: &[&str]) -> (Result<Vec<String>, String>, Duration) {
        let connection = Connection::host(self.endpoint.url(), Zeroizing::new(self.token.clone()));
        let request = UseSecrets {
            references: references.iter().map(|r| r.to_string()).collect(),
            command: vec!["deploy".to_owned()],
        };
        let started = Instant::now();
        let values = tokio::task::block_in_place(|| connection.use_secrets(&request))
            .map(|values| values.iter().map(|v| v.value().to_owned()).collect());
        (values, started.elapsed())
    }
}

fn on(group: GroupId) -> StandingApproval {
    StandingApproval {
        group,
        ends_at: None,
        shells: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unattended_run_gets_the_values_a_standing_approval_covers_with_no_approver_online() {
    let served = Served::start(true).await;

    let (values, _) = served.run(&[DEPLOY]);

    assert_eq!(values.unwrap(), ["deploy key-secret-value"]);
    let log = served.host.audit_records(10).unwrap();
    let used: Vec<_> = log
        .iter()
        .map(|record| (record.outcome, record.decided_by))
        .collect();
    assert_eq!(
        used,
        [(AuditOutcome::Allowed, Some(DecidingRule::StandingApproval))]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unattended_run_no_standing_approval_covers_is_refused_at_once() {
    let served = Served::start(true).await;
    let unapproved = Served::start(false).await;

    let (outside, outside_took) = served.run(&[DEPLOY, BANK]);
    let (none, none_took) = unapproved.run(&[DEPLOY]);

    for (refused, took) in [(outside, outside_took), (none, none_took)] {
        let refusal = refused.unwrap_err();
        assert!(refusal.contains("Standing approval"), "{refusal}");
        assert!(took < Duration::from_secs(10), "it waited {took:?}");
    }
}

/// A desktop gives the approval and saves the Vault file; the host, already serving, Merges it in.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_standing_approval_given_on_a_desktop_reaches_the_headless_host_serving_the_vault() {
    let served = Served::start(false).await;
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = served.file.open(&clock);

    desktop
        .set_standing_approval(vault, &served.pairing, on(served.dev))
        .unwrap();
    desktop.save_vault(vault).unwrap();

    let until = Instant::now() + Duration::from_secs(10);
    let reached = loop {
        let settings = served.host.agent_settings().unwrap();
        if settings
            .standing_approval(&served.pairing, served.dev)
            .is_some()
        {
            break true;
        }
        if Instant::now() > until {
            break false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(reached, "the host never Merged the approval in");
    assert_eq!(
        served.run(&[DEPLOY]).0.unwrap(),
        ["deploy key-secret-value"]
    );
}

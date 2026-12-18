//! Unattended work against a Headless host (ADR 0016 "Remote unattended work goes through a
//! Headless host"; spec Seam 3): `keefast-agent run`'s client, reaching `keefast-agent serve`
//! in-process with no Approver online, gets the values a Standing approval in the Vault file
//! covers without anyone being asked, and is refused at once for one no approval covers. An
//! approval given on a desktop reaches the host through the Vault file. A Vault an older
//! keefast saved with a Default agent policy of always allow is migrated to Standing approvals
//! when the host unlocks it, and saved.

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
    pairing: AgentPairingId,
    // Read only by the test of a Merge, which needs the Headless host's file watching (unix).
    #[cfg_attr(not(unix), allow(dead_code))]
    dev: GroupId,
    file: VaultFile,
}

/// How the Vault file a test serves lets `claude` work unattended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unattended {
    /// Not at all.
    No,
    /// Under a Standing approval on `Dev`.
    Approved,
    /// Under a Default agent policy of always allow, as an older keefast saved it.
    AlwaysAllow,
}

impl Served {
    /// Serves a Vault file holding `Dev/CI/deploy key` and `Personal/bank`, where `claude` works
    /// unattended as `unattended` says.
    async fn start(unattended: Unattended) -> Self {
        Self::start_with(unattended, false).await
    }

    /// [`Self::start`], with the Vault file's folder read-only from before the host starts if
    /// `read_only`, so the host can't save the Vault.
    async fn start_with(unattended: Unattended, read_only: bool) -> Self {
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
        match unattended {
            Unattended::No => {}
            Unattended::Approved => workspace
                .set_standing_approval(vault, claude.pairing.id(), on(dev))
                .unwrap(),
            Unattended::AlwaysAllow => workspace
                .set_vault_custom_data(
                    vault,
                    &[(
                        "keefast_DEFAULT_AGENT_POLICY".to_owned(),
                        "allow".to_owned(),
                    )],
                )
                .unwrap(),
        }
        workspace.save_vault(vault).unwrap();
        drop(workspace);
        if read_only {
            // The audit log, appended to in place, is made first, as an operator's would be.
            std::fs::write(file.path.with_file_name("audit.log"), b"").unwrap();
            set_read_only(&file, true);
        }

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
        self.run_as(&self.token, references)
    }

    /// [`Self::run`] for the pairing whose token is `token`.
    fn run_as(&self, token: &str, references: &[&str]) -> (Result<Vec<String>, String>, Duration) {
        let connection = Connection::host(self.endpoint.url(), Zeroizing::new(token.to_owned()));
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

/// Makes the folder holding the Vault file read-only, or writable again.
fn set_read_only(file: &VaultFile, read_only: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if read_only { 0o555 } else { 0o755 };
        let folder = file.path.parent().unwrap();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = (file, read_only);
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
    let served = Served::start(Unattended::Approved).await;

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
    let served = Served::start(Unattended::Approved).await;
    let unapproved = Served::start(Unattended::No).await;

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
    let served = Served::start(Unattended::No).await;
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

#[tokio::test(flavor = "multi_thread")]
async fn a_headless_host_serving_a_vault_saved_with_always_allow_runs_unattended_with_no_approver_online()
 {
    let served = Served::start(Unattended::AlwaysAllow).await;

    let (values, _) = served.run(&[DEPLOY, BANK]);

    assert_eq!(
        values.unwrap(),
        ["deploy key-secret-value", "bank-secret-value"]
    );
    let log = served.host.audit_records(10).unwrap();
    let used: Vec<_> = log
        .iter()
        .map(|record| (record.outcome, record.decided_by))
        .collect();
    let by_standing_approval = (AuditOutcome::Allowed, Some(DecidingRule::StandingApproval));
    assert_eq!(used, [by_standing_approval, by_standing_approval]);
    // The host saved the migration to the Vault file.
    let (saved, vault) = served.file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    let settings = saved.agent_settings(vault).unwrap();
    let root = saved.readable_vault(vault).unwrap().vault().root().id();
    assert_eq!(
        settings
            .standing_approval(&served.pairing, root)
            .and_then(|item| item.approval())
            .cloned(),
        Some(on(root))
    );
    let policy = saved
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .find(|(key, _)| key == "keefast_DEFAULT_AGENT_POLICY")
        .map(|(_, value)| value);
    assert_eq!(policy.as_deref(), Some("ask"));
}

/// An older keefast on a desktop sets always allow again and pairs another Agent; the host,
/// already serving, Merges it in and migrates it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn always_allow_a_merge_brings_back_is_migrated_by_the_headless_host_serving_the_vault() {
    let served = Served::start(Unattended::AlwaysAllow).await;
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    clock.advance(Duration::from_secs(60));
    let (mut older, vault) = served.file.open(&clock);
    let root = older.readable_vault(vault).unwrap().vault().root().id();

    let codex = older
        .create_agent_pairing(vault, "codex", vec![root], false)
        .unwrap();
    older
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_DEFAULT_AGENT_POLICY".to_owned(),
                "allow".to_owned(),
            )],
        )
        .unwrap();
    older.save_vault(vault).unwrap();

    let until = Instant::now() + Duration::from_secs(10);
    let migrated = loop {
        let settings = served.host.agent_settings().unwrap();
        if settings
            .standing_approval(codex.pairing.id(), root)
            .is_some()
        {
            break true;
        }
        if Instant::now() > until {
            break false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(migrated, "the host never migrated the Merged always allow");
    assert_eq!(
        served.run_as(&codex.token, &[DEPLOY]).0.unwrap(),
        ["deploy key-secret-value"]
    );
}

/// A Vault file the host can't save, such as one on a read-only mount: the migration stays in
/// the Vault the host holds, and decides uses, but the host can't lock until the file is
/// writable again.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_headless_host_that_cant_save_the_migration_still_runs_unattended_by_it() {
    use keefast_agent::host::HostState;

    let served = Served::start_with(Unattended::AlwaysAllow, true).await;
    let probe = served.file.path.with_file_name("probe");
    if std::fs::write(&probe, b"").is_ok() {
        // Run as root, which writes to a read-only folder anyway: nothing to test.
        let _ = std::fs::remove_file(probe);
        set_read_only(&served.file, false);
        return;
    }

    let (values, _) = served.run(&[DEPLOY]);

    assert_eq!(values.unwrap(), ["deploy key-secret-value"]);
    let decided: Vec<_> = served
        .host
        .audit_records(10)
        .unwrap()
        .iter()
        .map(|record| (record.outcome, record.decided_by))
        .collect();
    assert_eq!(
        decided,
        [(AuditOutcome::Allowed, Some(DecidingRule::StandingApproval))]
    );
    let (saved, vault) = served.file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    let still_allow = saved
        .readable_vault(vault)
        .unwrap()
        .vault()
        .custom_data()
        .any(|(key, value)| key == "keefast_DEFAULT_AGENT_POLICY" && value == "allow");
    assert!(still_allow, "the Vault file was saved after all");
    let host = Arc::clone(&served.host);
    let locked = tokio::task::spawn_blocking(move || host.lock())
        .await
        .unwrap();
    assert!(locked.is_err());
    assert_eq!(served.host.status().state, HostState::Locking);
    set_read_only(&served.file, false);
}
